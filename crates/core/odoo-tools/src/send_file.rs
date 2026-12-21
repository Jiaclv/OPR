//! Port of `odoo/tools/_vendor/send_file.py` (unit: tools-g).
//!
//! Vendored copy of `werkzeug.utils.send_file` (BSD-3-Clause, copyright 2007
//! Pallets) from werkzeug 2.x, kept in Odoo for backward compatibility with
//! older operating systems.
//!
//! The Python function returns a werkzeug `Response`; this crate has no
//! response type, so it builds a pure data result ([`SendFile`] with a
//! [`SendFileBody`]) implementing the `mimetype` / `download_name` /
//! `as_attachment` / `conditional` (ETag, Last-Modified, Range) / `max_age` /
//! cache-header computations, reading the file metadata with `std::fs`.
//! **odoo-http converts it to a response**: stream [`SendFileBody::File`]
//! from `offset` for `length` bytes (the HTTP layer applies `Range`), send
//! [`SendFileBody::Bytes`] as-is, hand [`SendFileBody::XSendFile`] to the
//! proxy server, drop the body for `HEAD`/`304` responses and render an
//! error page for the `416` status.
//!
//! Deviations from the Python source (see the status file): the WSGI environ
//! becomes [`SendFileRequest`]; `max_age` does not accept callables;
//! `response_class` is dropped; `RequestedRangeNotSatisfiable` is returned
//! as a `SendFile` with status 416 instead of being raised; the stdlib
//! `mimetypes` database is a small local table (the conditional-request
//! helpers — `parse_range_header`, `parse_etags`, `is_resource_modified`,
//! `http_date`/`parse_date`... — are ported from werkzeug's `http` module,
//! verified against werkzeug 3.1.9).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{NaiveDateTime};
use indexmap::IndexMap;
use once_cell::sync::Lazy;
use regex::Regex;
use unicode_normalization::UnicodeNormalization;

use odoo::prelude::*;

// ---------------------------------------------------------------------------
// Small helpers shared with werkzeug's http module
// ---------------------------------------------------------------------------

/// The token characters of RFC 7230 (`werkzeug.http._token_chars`).
fn is_token_char(c: char) -> bool {
    matches!(c, '!' | '#' | '$' | '%' | '&' | '\'' | '*' | '+' | '-' | '.' | '^' | '_' | '`' | '|' | '~')
        || c.is_ascii_alphanumeric()
}

/// `werkzeug.http.quote_header_value`: double quotes around a header value
/// unless it only contains token characters; `"` and `\` are escaped.
fn quote_header_value(value: &str) -> String {
    if value.is_empty() {
        return "\"\"".to_string();
    }
    if value.chars().all(is_token_char) {
        return value.to_string();
    }
    let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

/// `werkzeug.http.dump_options_header`: `header; key=value` pairs, values of
/// keys ending with `*` are not quoted.
fn dump_options_header(header: &str, options: &[(&str, String)]) -> String {
    let mut segments = vec![header.to_string()];
    for (key, value) in options {
        if key.ends_with('*') {
            segments.push(format!("{key}={value}"));
        } else {
            segments.push(format!("{key}={}", quote_header_value(value)));
        }
    }
    segments.join("; ")
}

/// `werkzeug.urls.url_quote(download_name, safe="")`: percent-encode every
/// byte except the unreserved characters.
fn url_quote(s: &str) -> String {
    let mut out = String::new();
    for &byte in s.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// `zlib.adler32(data) & 0xFFFFFFFF`.
fn adler32(data: &[u8]) -> u32 {
    let mut a: u64 = 1;
    let mut b: u64 = 0;
    for &byte in data {
        a = (a + u64::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    ((b << 16) | a) as u32
}

/// `http_date()`: RFC 2822 date from a naive datetime assumed to be UTC.
pub fn http_date(datetime: NaiveDateTime) -> String {
    datetime.format("%a, %d %b %Y %H:%M:%S GMT").to_string()
}

/// `http_date(timestamp)`: from a float timestamp (floored to seconds).
pub fn http_date_from_timestamp(timestamp: f64) -> String {
    let secs = timestamp.floor() as i64;
    match chrono::DateTime::from_timestamp(secs, 0) {
        Some(dt) => http_date(dt.naive_utc()),
        None => String::new(),
    }
}

fn now_unix_timestamp() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// `werkzeug.http.parse_date`: parse an RFC 2822 (or RFC 850 / asctime)
/// date into a naive UTC datetime, or `None` on failure. Non-UTC numeric
/// time zones are not resolved (they are treated like UTC).
pub fn parse_date(value: Option<&str>) -> Option<NaiveDateTime> {
    let value = value?.trim();
    let formats = [
        "%a, %d %b %Y %H:%M:%S GMT",
        "%a, %d %b %Y %H:%M:%S",
        "%d %b %Y %H:%M:%S GMT",
        "%d %b %Y %H:%M:%S",
        "%A, %d-%b-%y %H:%M:%S GMT",
        "%A, %d-%b-%y %H:%M:%S",
        "%a %b %e %H:%M:%S %Y",
    ];
    for format in formats {
        if let Ok(dt) = NaiveDateTime::parse_from_str(value, format) {
            return Some(dt);
        }
    }
    None
}

/// A parsed etag header (`werkzeug.datastructures.ETags`).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct ETags {
    star_tag: bool,
    strong: HashSet<String>,
    weak: HashSet<String>,
}

impl ETags {
    /// `bool(etags)`.
    pub fn is_empty(&self) -> bool {
        !self.star_tag && self.strong.is_empty() && self.weak.is_empty()
    }

    /// `contains(etag)`: strong comparison, `*` matches everything.
    pub fn contains(&self, etag: &str) -> bool {
        self.star_tag || self.strong.contains(etag)
    }

    /// `contains_weak(etag)`: weak comparison.
    pub fn contains_weak(&self, etag: &str) -> bool {
        self.weak.contains(etag) || self.contains(etag)
    }

    /// `is_strong(etag)`.
    pub fn is_strong(&self, etag: &str) -> bool {
        self.strong.contains(etag)
    }
}

/// `werkzeug.http.unquote_etag(etag)`: `(etag, weak)`.
fn unquote_etag(etag: Option<&str>) -> (Option<String>, bool) {
    let Some(tag) = etag.filter(|e| !e.is_empty()) else {
        return (None, false);
    };
    let mut weak = false;
    let mut tag = tag;
    if let Some(rest) = tag.strip_prefix("W/").or_else(|| tag.strip_prefix("w/")) {
        weak = true;
        tag = rest;
    }
    if tag.starts_with('"') && tag.ends_with('"') && tag.len() >= 2 {
        (Some(tag[1..tag.len() - 1].to_string()), weak)
    } else {
        // invalid unquoted
        (Some(tag.to_string()), weak)
    }
}

/// `werkzeug.http.parse_etags(value)`: parse an etag header.
pub fn parse_etags(value: Option<&str>) -> ETags {
    let Some(value) = value.filter(|v| !v.is_empty()) else {
        return ETags::default();
    };
    if value == "*" {
        return ETags { star_tag: true, ..Default::default() };
    }
    static ETAG_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r#"^[ \t]*([Ww]/)?(?:"([^"]*)"|([^" \t,]+))[ \t]*(?:,|\z)"#).unwrap());
    let mut etags = ETags::default();
    let mut pos = 0usize;
    loop {
        if let Some(caps) = ETAG_RE.captures(&value[pos..]) {
            let is_weak = caps.get(1).is_some();
            let tag = caps.get(2).or_else(|| caps.get(3)).map(|m| m.as_str().to_string()).unwrap_or_default();
            pos += caps.get(0).unwrap().end();
            if is_weak {
                etags.weak.insert(tag);
            } else {
                etags.strong.insert(tag);
            }
            continue;
        }
        // Skip invalid chars until the next comma.
        match value[pos..].find(',') {
            Some(idx) => pos += idx + 1,
            None => break,
        }
    }
    etags
}

/// `werkzeug.http.quote_etag`.
fn quote_etag(etag: &str) -> OdooResult<String> {
    if etag.contains('"') {
        return Err(OdooError::internal("invalid etag"));
    }
    Ok(format!("\"{etag}\""))
}

/// `werkzeug.datastructures.IfRange`.
#[derive(Debug, Default, Clone, PartialEq)]
struct IfRange {
    etag: Option<String>,
    date: Option<NaiveDateTime>,
}

/// `werkzeug.http.parse_if_range_header`.
fn parse_if_range_header(value: Option<&str>) -> IfRange {
    match value.filter(|v| !v.is_empty()) {
        None => IfRange::default(),
        Some(value) => match parse_date(Some(value)) {
            Some(date) => IfRange { etag: None, date: Some(date) },
            // drop weakness information
            None => IfRange { etag: unquote_etag(Some(value)).0, date: None },
        },
    }
}

/// `werkzeug.http.is_byte_range_valid`.
fn is_byte_range_valid(start: i64, stop: i64, length: Option<i64>) -> bool {
    match length {
        None => false,
        Some(0) => true,
        Some(length) => 0 <= start && start < stop && stop <= length,
    }
}

/// A parsed `Range` header (`werkzeug.datastructures.Range`).
#[derive(Debug, Clone, PartialEq)]
pub struct Range {
    pub units: String,
    /// `(begin, end)` pairs, `end` non-inclusive (`None` for suffix ranges).
    pub ranges: Vec<(i64, Option<i64>)>,
}

impl Range {
    /// `range_for_length(length)`: the `(start, stop)` tuple when the range
    /// is for bytes, there is exactly one range and it is satisfiable.
    pub fn range_for_length(&self, length: Option<i64>) -> Option<(i64, i64)> {
        if self.units != "bytes" || length.is_none() || self.ranges.len() != 1 {
            return None;
        }
        let (mut start, mut end) = self.ranges[0];
        if end.is_none() {
            end = length;
            if start < 0 {
                start += length.unwrap();
            }
        }
        if is_byte_range_valid(start, end.unwrap(), length) {
            Some((start, end.unwrap().min(length.unwrap())))
        } else {
            None
        }
    }

    /// `to_content_range_header(length)`.
    pub fn to_content_range_header(&self, length: Option<i64>) -> Option<String> {
        self.range_for_length(length)
            .map(|(start, stop)| format!("{} {}-{}/{}", self.units, start, stop - 1, length.unwrap()))
    }
}

/// A strict base-10 int (`werkzeug._internal._plain_int`).
fn plain_int(value: &str) -> Option<i64> {
    let digits = value.strip_prefix('-').unwrap_or(value);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    value.parse().ok()
}

/// `werkzeug.http.parse_range_header(value)`: parse a `Range` header; `None`
/// when the header is missing or malformed.
pub fn parse_range_header(value: Option<&str>) -> Option<Range> {
    let value = value?;
    if value.is_empty() || !value.contains('=') {
        return None;
    }
    let (units, rng) = value.split_once('=')?;
    let units = units.trim_matches([' ', '\t']).to_lowercase();
    let mut ranges = Vec::new();
    let mut last_end: i64 = 0;
    for item in rng.split(',') {
        let item = item.trim_matches([' ', '\t']);
        if !item.contains('-') {
            return None;
        }
        let (begin, end) = if item.starts_with('-') {
            if last_end < 0 {
                return None;
            }
            // -0 will parse to 0, and is an invalid suffix length.
            let begin = plain_int(item)?;
            if begin == 0 {
                return None;
            }
            last_end = -1;
            (begin, None)
        } else {
            let (begin_str, end_str) = item.split_once('-')?;
            let begin_str = begin_str.trim_matches([' ', '\t']);
            let end_str = end_str.trim_matches([' ', '\t']);
            let begin = plain_int(begin_str)?;
            if begin < last_end || last_end < 0 {
                return None;
            }
            let (end, new_last_end) = if !end_str.is_empty() {
                let end = plain_int(end_str).map(|v| v + 1)?;
                if begin >= end {
                    return None;
                }
                (Some(end), end)
            } else {
                (None, -1)
            };
            last_end = new_last_end;
            (begin, end)
        };
        ranges.push((begin, end));
    }
    Some(Range { units, ranges })
}

// ---------------------------------------------------------------------------
// mimetypes.guess_type (a small local table standing in for the stdlib)
// ---------------------------------------------------------------------------

/// `mimetypes.guess_type(filename)`: a subset of the Python 3.13 stdlib
/// database (values verified locally) plus the `encodings_map`, with the
/// overrides `odoo/_monkeypatches/mimetypes.py` installs through
/// `mimetypes.add_type`: the font types (`.woff`, `.eot`, `.ttf`) that older
/// systems miss and the `.svg` / `.js` values that can be wrong on Windows
/// (`.js` must be `text/javascript`, or loading js files from an addon's
/// static folder breaks).
pub fn guess_type(filename: &str) -> (Option<&'static str>, Option<String>) {
    const TYPES_MAP: &[(&str, &str)] = &[
        (".avif", "image/avif"),
        (".css", "text/css"),
        (".csv", "application/vnd.ms-excel"),
        (".doc", "application/msword"),
        (".eot", "application/vnd.ms-fontobject"),
        (".flac", "audio/x-flac"),
        (".gif", "image/gif"),
        (".htm", "text/html"),
        (".html", "text/html"),
        (".ico", "image/x-icon"),
        (".jpg", "image/jpeg"),
        (".jpeg", "image/jpeg"),
        (".js", "text/javascript"),
        (".json", "application/json"),
        (".md", "text/markdown"),
        (".mjs", "text/javascript"),
        (".mp3", "audio/mpeg"),
        (".mp4", "video/mp4"),
        (".ogg", "audio/ogg"),
        (".pdf", "application/pdf"),
        (".png", "image/png"),
        (".rtf", "application/msword"),
        (".svg", "image/svg+xml"),
        (".tar", "application/x-tar"),
        (".ttf", "application/x-font-ttf"),
        (".txt", "text/plain"),
        (".wasm", "application/wasm"),
        (".wav", "audio/wav"),
        (".webm", "video/webm"),
        (".webp", "image/webp"),
        (".woff", "application/font-woff"),
        (".xls", "application/vnd.ms-excel"),
        (".xml", "text/xml"),
        (".zip", "application/x-zip-compressed"),
    ];
    const ENCODINGS_MAP: &[(&str, &str)] =
        &[(".gz", "gzip"), (".bz2", "bzip2"), (".xz", "xz"), (".br", "brotli"), (".Z", "compress")];
    /// `.tgz`, `.taz` and `.tz` are all mapped to `.tar.gz` (the stdlib
    /// `suffix_map`).
    const SUFFIX_MAP: &[(&str, &str)] =
        &[(".svgz", ".svg.gz"), (".tgz", ".tar.gz"), (".taz", ".tar.gz"), (".tz", ".tar.gz")];

    let (base, ext) = splitext(filename);
    let mut ext = ext.to_string();
    // while ext.lower() in suffix_map: base, ext = splitext(base + suffix_map[ext.lower()])
    // (with the stdlib suffix_map this applies at most once: every target
    // ends with ".gz", which is not in the map)
    let base: String = match SUFFIX_MAP.iter().find(|(e, _)| *e == ext.to_lowercase()) {
        Some((_, target)) => {
            let joined = format!("{base}{target}");
            let (next, next_ext) = splitext(&joined);
            ext = if next.is_empty() { String::new() } else { next_ext.to_string() };
            next.to_string()
        }
        None => base.to_string(),
    };
    // encodings_map is case sensitive
    let encoding = ENCODINGS_MAP.iter().find(|(e, _)| *e == ext).map(|(_, enc)| enc.to_string());
    // base, ext = splitext(base) — only the extension matters from here on
    if encoding.is_some() {
        let (next, next_ext) = splitext(&base);
        ext = if next.is_empty() { String::new() } else { next_ext.to_string() };
    }
    let ext = ext.to_lowercase();
    let type_ = TYPES_MAP.iter().find(|(e, _)| *e == ext).map(|(_, t)| *t);
    (type_, encoding)
}

/// `os.path.splitext`: `("x.tar.gz")` → `("x.tar", ".gz")`; a leading dot is
/// not an extension.
fn splitext(filename: &str) -> (&str, &str) {
    match filename.rfind('.') {
        Some(0) | None => (filename, ""),
        Some(index) => (&filename[..index], &filename[index..]),
    }
}

// ---------------------------------------------------------------------------
// send_file
// ---------------------------------------------------------------------------

/// The first argument of `send_file`: a file path or in-memory data (the
/// Rust stand-in for a binary-mode file object / `BytesIO`).
#[derive(Debug, Clone)]
pub enum SendFileSource {
    Path(PathBuf),
    Bytes(Vec<u8>),
}

/// `etag=True | False | "<value>"`.
#[derive(Debug, Clone)]
pub enum Etag {
    Yes,
    No,
    Value(String),
}

/// The parts of the WSGI environ `make_conditional` reads
/// (`REQUEST_METHOD`, `HTTP_IF_MODIFIED_SINCE`, `HTTP_IF_NONE_MATCH`,
/// `HTTP_IF_RANGE`, `HTTP_IF_MATCH`, `HTTP_RANGE`).
#[derive(Debug, Clone, Default)]
pub struct SendFileRequest {
    pub method: String,
    pub if_modified_since: Option<String>,
    pub if_none_match: Option<String>,
    pub if_range: Option<String>,
    pub if_match: Option<String>,
    pub range: Option<String>,
}

impl SendFileRequest {
    /// Build the request from a WSGI environ (an `Object`).
    pub fn from_environ(environ: &Object) -> Self {
        let get = |key: &str| environ.get(key).and_then(Value::as_str).filter(|v| !v.is_empty()).map(str::to_string);
        SendFileRequest {
            method: environ.get("REQUEST_METHOD").and_then(Value::as_str).unwrap_or("").to_string(),
            if_modified_since: get("HTTP_IF_MODIFIED_SINCE"),
            if_none_match: get("HTTP_IF_NONE_MATCH"),
            if_range: get("HTTP_IF_RANGE"),
            if_match: get("HTTP_IF_MATCH"),
            range: get("HTTP_RANGE"),
        }
    }
}

/// The body of the built response: the HTTP layer streams it.
#[derive(Debug, Clone, PartialEq)]
pub enum SendFileBody {
    /// Stream `length` bytes of the file starting at `offset` (a `Range`
    /// response has a non-zero offset).
    File { path: PathBuf, offset: u64, length: u64 },
    /// In-memory data (the `BytesIO` case), already sliced for a `Range`.
    Bytes(Vec<u8>),
    /// `X-Sendfile` was requested: the HTTP/proxy server sends the file.
    XSendFile(PathBuf),
}

/// The pure-data result of [`send_file`] (the werkzeug `Response`).
#[derive(Debug, Clone, PartialEq)]
pub struct SendFile {
    /// The response status (200, 206, 304, 412 or 416).
    pub status: u16,
    /// The response headers, in insertion order.
    pub headers: IndexMap<String, String>,
    pub body: SendFileBody,
}

/// The response under construction: the werkzeug `Response` attributes the
/// vendored `send_file` touches.
struct Response {
    status: u16,
    headers: IndexMap<String, String>,
    cache_control: IndexMap<&'static str, Option<String>>,
    etag: Option<String>,
    expires: Option<String>,
    /// the `(start, length)` applied by a successful range request
    applied_range: Option<(u64, u64)>,
}

impl Response {
    fn cache_control_header(&self) -> String {
        self.cache_control
            .iter()
            .map(|(key, value)| match value {
                Some(value) => format!("{key}={value}"),
                None => key.to_string(),
            })
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// `send_file(path_or_file, environ, ...)`: send the contents of a file to
/// the client.
///
/// Never pass file paths provided by a user. The path is assumed to be
/// trusted, so a user could craft a path to access a file you didn't intend.
#[allow(clippy::too_many_arguments)]
pub fn send_file(
    path_or_file: SendFileSource,
    environ: &SendFileRequest,
    mimetype: Option<&str>,
    as_attachment: bool,
    download_name: Option<&str>,
    conditional: bool,
    etag: Etag,
    last_modified: Option<NaiveDateTime>,
    max_age: Option<i64>,
    use_x_sendfile: bool,
    _root_path: Option<&Path>,
) -> OdooResult<SendFile> {
    let mut path: Option<PathBuf> = None;
    let mut size: Option<u64> = None;
    let mut mtime: Option<f64> = None;
    let mut inline_bytes: Option<Vec<u8>> = None;
    let mut headers: IndexMap<String, String> = IndexMap::new();

    let mut download_name = download_name.map(str::to_string);
    match path_or_file {
        SendFileSource::Path(p) => {
            let full = match _root_path {
                Some(root) => root.join(&p),
                None => absolute_path(&p),
            };
            let stat = std::fs::metadata(&full)?;
            size = Some(stat.len());
            mtime = stat.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs_f64());
            path = Some(full);
            if download_name.is_none() {
                download_name = path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
            }
        }
        SendFileSource::Bytes(bytes) => inline_bytes = Some(bytes),
    }

    let mut mimetype = mimetype.map(str::to_string);
    if mimetype.is_none() {
        let Some(download_name) = &download_name else {
            return Err(OdooError::internal(
                "Unable to detect the MIME type because a file name is not available. \
                 Either set 'download_name', pass a path instead of a file, or set 'mimetype'.",
            ));
        };
        let (guessed, encoding) = guess_type(download_name);
        // Don't send encoding for attachments, it causes browsers to save
        // decompressed tar.gz files.
        if let Some(encoding) = encoding.filter(|_| !as_attachment) {
            headers.insert("Content-Encoding".to_string(), encoding.to_string());
            if use_x_sendfile && path.is_some() {
                headers.insert("X-Accel-Charset".to_string(), encoding.to_string());
            }
        }
        mimetype = Some(guessed.unwrap_or("application/octet-stream").to_string());
    }
    // get_content_type: text-like mimetypes carry the charset
    let mimetype = mimetype.unwrap();
    let content_type = if mimetype.starts_with("text/")
        || matches!(
            mimetype.as_str(),
            "application/ecmascript"
                | "application/javascript"
                | "application/sql"
                | "application/xml"
                | "application/xml-dtd"
                | "application/xml-external-parsed-entity"
        )
        || mimetype.ends_with("+xml")
    {
        format!("{mimetype}; charset=utf-8")
    } else {
        mimetype
    };
    headers.insert("Content-Type".to_string(), content_type);

    if let Some(download_name) = &download_name {
        let names: Vec<(&str, String)> = if download_name.is_ascii() {
            vec![("filename", download_name.clone())]
        } else {
            // the UnicodeEncodeError path: an ASCII-folded filename plus the
            // RFC 5987 filename* parameter
            let simple: String = download_name.nfkd().filter(|c| c.is_ascii()).collect();
            let quoted = url_quote(download_name);
            vec![("filename", simple), ("filename*", format!("UTF-8''{quoted}"))]
        };
        let value = if as_attachment { "attachment" } else { "inline" };
        headers.insert("Content-Disposition".to_string(), dump_options_header(value, &names));
    } else if as_attachment {
        return Err(OdooError::internal(
            "No name provided for attachment. Either set 'download_name' or pass a path instead of a file.",
        ));
    }

    // the body source; the `File` length/offset are set after the conditional
    // processing
    let body_source: SendFileBody = if use_x_sendfile && path.is_some() {
        let path = path.clone().unwrap();
        headers.insert("X-Sendfile".to_string(), path.display().to_string());
        SendFileBody::XSendFile(path)
    } else if let Some(bytes) = inline_bytes {
        size = Some(bytes.len() as u64); // BytesIO: size = getbuffer().nbytes
        SendFileBody::Bytes(bytes)
    } else {
        SendFileBody::File { path: path.clone().unwrap(), offset: 0, length: size.unwrap_or(0) }
    };

    let mut rv =
        Response { status: 200, headers, cache_control: IndexMap::new(), etag: None, expires: None, applied_range: None };

    if let Some(size) = size {
        rv.headers.insert("Content-Length".to_string(), size.to_string());
    }

    if let Some(last_modified) = last_modified {
        rv.headers.insert("Last-Modified".to_string(), http_date(last_modified));
    } else if let Some(mtime) = mtime {
        rv.headers.insert("Last-Modified".to_string(), http_date_from_timestamp(mtime));
    }

    rv.cache_control.insert("no-cache", None);

    if let Some(max_age) = max_age {
        if max_age > 0 {
            rv.cache_control.shift_remove("no-cache");
            rv.cache_control.insert("public", None);
        }
        rv.cache_control.insert("max-age", Some(max_age.to_string()));
        rv.expires = Some(http_date_from_timestamp(now_unix_timestamp() + max_age as f64));
    }

    match etag {
        Etag::Value(etag) => {
            let quoted = quote_etag(&etag)?;
            rv.headers.insert("ETag".to_string(), quoted);
            rv.etag = Some(etag);
        }
        Etag::Yes if path.is_some() => {
            let check = adler32(path.as_ref().unwrap().to_string_lossy().as_bytes());
            let mtime_repr = mtime.map(odoo::value::py_float_repr).unwrap_or_default();
            let etag = format!("{mtime_repr}-{}-{check}", size.unwrap_or(0));
            let quoted = quote_etag(&etag)?;
            rv.headers.insert("ETag".to_string(), quoted);
            rv.etag = Some(etag);
        }
        _ => {}
    }

    if conditional {
        let not_satisfiable = make_conditional(&mut rv, environ, true, size.map(|s| s as i64))?;
        // Some x-sendfile implementations incorrectly ignore the 304 status
        // code and send the file anyway.
        if !not_satisfiable && rv.status == 304 {
            rv.headers.shift_remove("X-Sendfile");
        }
    }

    rv.headers.insert("Cache-Control".to_string(), rv.cache_control_header());
    if let Some(expires) = rv.expires.take() {
        rv.headers.insert("Expires".to_string(), expires);
    }

    // apply the range to the body source
    let body = match body_source {
        SendFileBody::File { path, .. } => match rv.applied_range {
            Some((start, length)) => SendFileBody::File { path, offset: start, length },
            None => SendFileBody::File { path, offset: 0, length: size.unwrap_or(0) },
        },
        SendFileBody::Bytes(bytes) => match rv.applied_range {
            Some((start, length)) => SendFileBody::Bytes(bytes[start as usize..(start + length) as usize].to_vec()),
            None => SendFileBody::Bytes(bytes),
        },
        x_sendfile => x_sendfile,
    };

    Ok(SendFile { status: rv.status, headers: rv.headers, body })
}

/// `os.path.abspath` (lexical: the cwd is prepended for relative paths).
fn absolute_path(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    }
}

/// `rv.make_conditional(environ, accept_ranges=True, complete_length=size)`.
/// This does nothing if the request method is anything but GET or HEAD. An
/// unsatisfiable range request yields the `RequestedRangeNotSatisfiable`
/// response (status 416 with its `Content-Range` header) instead of raising;
/// the return value tells whether that happened.
fn make_conditional(rv: &mut Response, environ: &SendFileRequest, accept_ranges: bool, complete_length: Option<i64>) -> OdooResult<bool> {
    if !matches!(environ.method.as_str(), "GET" | "HEAD") {
        return Ok(false);
    }
    // if the date is not in the headers, add it now. We however will not
    // override an already existing header.
    if !rv.headers.contains_key("Date") {
        rv.headers.insert("Date".to_string(), http_date_from_timestamp(now_unix_timestamp()));
    }
    let is206 = process_range_request(rv, environ, complete_length, accept_ranges)?;
    if rv.status == 416 {
        // the RequestedRangeNotSatisfiable response is ready
        return Ok(true);
    }
    if !is206 && !is_resource_modified(environ, rv.etag.as_deref(), rv.headers.get("Last-Modified").map(String::as_str), true) {
        if !parse_etags(environ.if_match.as_deref()).is_empty() {
            rv.status = 412;
        } else {
            rv.status = 304;
        }
    }
    // automatically_set_content_length is true and Content-Length is already
    // in the headers (set from the size before), so nothing to do here.
    Ok(false)
}

/// `_process_range_request(environ, complete_length, accept_ranges)`.
/// Returns `Ok(true)` when the Range Request was fulfilled (a 206 response).
fn process_range_request(rv: &mut Response, environ: &SendFileRequest, complete_length: Option<i64>, accept_ranges: bool) -> OdooResult<bool> {
    if !accept_ranges {
        return Ok(false);
    }
    rv.headers.insert("Accept-Ranges".to_string(), "bytes".to_string());

    if !complete_length.is_some_and(|length| length != 0)
        || !is_range_request_processable(environ, rv.etag.as_deref(), rv.headers.get("Last-Modified").map(String::as_str))
    {
        return Ok(false);
    }

    let Some(parsed_range) = parse_range_header(environ.range.as_deref()) else {
        return unsatisfiable(rv, complete_length);
    };
    let Some(range_tuple) = parsed_range.range_for_length(complete_length) else {
        return unsatisfiable(rv, complete_length);
    };
    let content_range_header = parsed_range
        .to_content_range_header(complete_length)
        .ok_or_else(|| OdooError::internal("content range not satisfiable"))?;

    let content_length = range_tuple.1 - range_tuple.0;
    rv.headers.insert("Content-Length".to_string(), content_length.to_string());
    rv.headers.insert("Content-Range".to_string(), content_range_header);
    rv.status = 206;
    rv.applied_range = Some((range_tuple.0.max(0) as u64, content_length as u64));
    Ok(true)
}

/// The `RequestedRangeNotSatisfiable` exception converted to a response: a
/// 416 status with the `Content-Range: <units> */<length>` header (odoo-http
/// renders the error page for the body).
fn unsatisfiable(rv: &mut Response, complete_length: Option<i64>) -> OdooResult<bool> {
    rv.status = 416;
    rv.headers.insert(
        "Content-Range".to_string(),
        format!("bytes */{}", complete_length.map(|l| l.to_string()).unwrap_or_else(|| "*".to_string())),
    );
    Ok(false)
}

/// `_is_range_request_processable(environ)`: `True` if the `Range` header is
/// present and the underlying resource is considered unchanged when compared
/// with `If-Range`.
fn is_range_request_processable(environ: &SendFileRequest, etag: Option<&str>, last_modified: Option<&str>) -> bool {
    environ.range.is_some() && (environ.if_range.is_none() || !is_resource_modified(environ, etag, last_modified, false))
}

/// `werkzeug.http.is_resource_modified` (the sansio implementation): whether
/// the resource was modified compared to the request condition headers.
fn is_resource_modified(environ: &SendFileRequest, etag: Option<&str>, last_modified: Option<&str>, ignore_if_range: bool) -> bool {
    let mut unmodified = false;
    // HTTP doesn't use microsecond, remove it to avoid false positive
    // comparisons (parse_date already yields second granularity); naive
    // datetimes are UTC
    let last_modified = parse_date(last_modified);

    let mut if_range: Option<IfRange> = None;
    if !ignore_if_range && environ.range.is_some() {
        // A server MUST ignore an If-Range header field received in a request
        // that does not contain a Range header field.
        if_range = Some(parse_if_range_header(environ.if_range.as_deref()));
    }

    let modified_since = match &if_range {
        Some(IfRange { date: Some(date), .. }) => Some(*date),
        _ => parse_date(environ.if_modified_since.as_deref()),
    };

    if let (Some(modified_since), Some(last_modified)) = (modified_since, last_modified) {
        if last_modified <= modified_since {
            unmodified = true;
        }
    }

    if let Some(etag) = etag.filter(|e| !e.is_empty()) {
        let (etag, _) = unquote_etag(Some(etag));
        let Some(etag) = etag else { return !unmodified };
        let if_range_etag = if_range.as_ref().and_then(|ir| ir.etag.clone());
        if let Some(if_range_etag) = if_range_etag {
            unmodified = if_range_etag == etag;
        } else {
            // "A recipient MUST use the weak comparison function when
            // comparing entity-tags for If-None-Match"
            let if_none_match = parse_etags(environ.if_none_match.as_deref());
            if !if_none_match.is_empty() {
                unmodified = if_none_match.contains_weak(&etag);
            }
            // "Origin server MUST use the strong comparison function when
            // comparing entity-tags for If-Match"
            let if_match = parse_etags(environ.if_match.as_deref());
            if !if_match.is_empty() {
                unmodified = !if_match.is_strong(&etag);
            }
        }
    }

    !unmodified
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn request(method: &str) -> SendFileRequest {
        SendFileRequest { method: method.to_string(), ..Default::default() }
    }

    fn header<'a>(file: &'a SendFile, name: &str) -> &'a str {
        file.headers.get(name).map(String::as_str).unwrap_or_else(|| panic!("no header {name}: {:?}", file.headers))
    }

    /// Helpers used in tests below.
    fn write_temp_file(content: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("report.txt");
        fs::write(&path, content).unwrap();
        (dir, path)
    }

    #[test]
    fn basic_file_response() {
        let (_dir, path) = write_temp_file("hello world");
        let file = send_file(SendFileSource::Path(path.clone()), &request("GET"), None, false, None, true, Etag::Yes, None, None, false, None).unwrap();
        assert_eq!(file.status, 200);
        assert_eq!(header(&file, "Content-Type"), "text/plain; charset=utf-8");
        assert_eq!(header(&file, "Content-Length"), "11");
        assert_eq!(header(&file, "Accept-Ranges"), "bytes");
        assert_eq!(header(&file, "Cache-Control"), "no-cache");
        assert!(header(&file, "Content-Disposition").contains("inline; filename=report.txt"), "{:?}", file.headers);
        // Last-Modified comes from the file mtime
        let stat = fs::metadata(&path).unwrap();
        let mtime = stat.modified().unwrap().duration_since(UNIX_EPOCH).unwrap().as_secs_f64();
        assert_eq!(header(&file, "Last-Modified"), http_date_from_timestamp(mtime));
        // ETag: "mtime-size-adler32"
        let check = adler32(path.to_string_lossy().as_bytes());
        let want = format!("\"{}-{}-{check}\"", mtime.to_string(), 11);
        assert_eq!(header(&file, "ETag"), want, "{:?}", file.headers);
        // the body streams the whole file
        assert_eq!(file.body, SendFileBody::File { path, offset: 0, length: 11 });
    }

    #[test]
    fn download_name_variants() {
        let (_dir, path) = write_temp_file("x");
        let file = send_file(
            SendFileSource::Path(path),
            &request("GET"),
            None,
            true,
            Some("my report.txt"),
            false,
            Etag::No,
            None,
            None,
            false,
            None,
        )
        .unwrap();
        assert_eq!(header(&file, "Content-Disposition"), "attachment; filename=\"my report.txt\"");

        let (_dir, path) = write_temp_file("x");
        let file = send_file(
            SendFileSource::Path(path),
            &request("GET"),
            None,
            true,
            Some("études.pdf"),
            false,
            Etag::No,
            None,
            None,
            false,
            None,
        )
        .unwrap();
        // the ASCII-folded name keeps the extension and is a token: no quotes
        assert_eq!(
            header(&file, "Content-Disposition"),
            format!("attachment; filename=etudes.pdf; filename*=UTF-8''{}", url_quote("études.pdf"))
        );
        // the content type is guessed from the download name
        assert_eq!(header(&file, "Content-Type"), "application/pdf");
    }

    #[test]
    fn bytes_source_and_gzip_encoding() {
        let file = send_file(SendFileSource::Bytes(b"hello".to_vec()), &request("GET"), None, false, None, false, Etag::No, None, None, false, None);
        assert!(file.is_err()); // no name to detect the mime type
        let file = send_file(SendFileSource::Bytes(b"hello".to_vec()), &request("GET"), None, false, Some("a.html"), false, Etag::No, None, None, false, None).unwrap();
        assert_eq!(header(&file, "Content-Type"), "text/html; charset=utf-8");
        assert_eq!(file.body, SendFileBody::Bytes(b"hello".to_vec()));
        assert_eq!(header(&file, "Content-Length"), "5");

        // an encoded file carries its encoding, unless it is an attachment
        let file = send_file(SendFileSource::Bytes(b"x".to_vec()), &request("GET"), None, false, Some("data.tar.gz"), false, Etag::No, None, None, false, None).unwrap();
        assert_eq!(header(&file, "Content-Type"), "application/x-tar");
        assert_eq!(header(&file, "Content-Encoding"), "gzip");
        let file = send_file(SendFileSource::Bytes(b"x".to_vec()), &request("GET"), None, true, Some("data.tar.gz"), false, Etag::No, None, None, false, None).unwrap();
        assert!(file.headers.get("Content-Encoding").is_none());
    }

    #[test]
    fn conditional_not_modified() {
        let (_dir, path) = write_temp_file("hello");
        let file = send_file(SendFileSource::Path(path), &request("GET"), None, false, None, true, Etag::Yes, None, None, false, None).unwrap();
        let etag = header(&file, "ETag").to_string();
        let last_modified = header(&file, "Last-Modified").to_string();

        // If-None-Match matching the etag → 304
        let mut req = request("GET");
        req.if_none_match = Some(etag.clone());
        let file = send_file(
            SendFileSource::Path(_dir.path().join("report.txt")),
            &req,
            None,
            false,
            None,
            true,
            Etag::Yes,
            None,
            None,
            false,
            None,
        )
        .unwrap();
        assert_eq!(file.status, 304);
        assert!(file.headers.get("X-Sendfile").is_none());
        assert_eq!(header(&file, "ETag"), etag);

        // If-Modified-Since at the same date → 304
        let mut req = request("GET");
        req.if_modified_since = Some(last_modified.clone());
        let file = send_file(
            SendFileSource::Path(_dir.path().join("report.txt")),
            &req,
            None,
            false,
            None,
            true,
            Etag::Yes,
            None,
            None,
            false,
            None,
        )
        .unwrap();
        assert_eq!(file.status, 304);

        // If-Modified-Since later than the file → 304
        let mut req = request("GET");
        req.if_modified_since = Some(http_date_from_timestamp(now_unix_timestamp() + 1000.0));
        let file = send_file(
            SendFileSource::Path(_dir.path().join("report.txt")),
            &req,
            None,
            false,
            None,
            true,
            Etag::Yes,
            None,
            None,
            false,
            None,
        )
        .unwrap();
        assert_eq!(file.status, 304);

        // If-Modified-Since before the file → 200
        let mut req = request("GET");
        req.if_modified_since = Some("Mon, 01 Jan 1990 00:00:00 GMT".to_string());
        let file = send_file(
            SendFileSource::Path(_dir.path().join("report.txt")),
            &req,
            None,
            false,
            None,
            true,
            Etag::Yes,
            None,
            None,
            false,
            None,
        )
        .unwrap();
        assert_eq!(file.status, 200);

        // If-Match with a different etag and an unchanged resource → 412
        let mut req = request("GET");
        req.if_match = Some("\"other\"".to_string());
        let file = send_file(
            SendFileSource::Path(_dir.path().join("report.txt")),
            &req,
            None,
            false,
            None,
            true,
            Etag::Yes,
            None,
            None,
            false,
            None,
        )
        .unwrap();
        assert_eq!(file.status, 412);

        // HEAD does not get a conditional response
        let file = send_file(SendFileSource::Path(_dir.path().join("report.txt")), &request("HEAD"), None, false, None, true, Etag::Yes, None, None, false, None).unwrap();
        assert_eq!(file.status, 200);
    }

    #[test]
    fn range_requests() {
        let content = "0123456789";
        let (_dir, path) = write_temp_file(content);
        let full_send = |req: &SendFileRequest| {
            send_file(SendFileSource::Path(path.clone()), req, None, false, None, true, Etag::No, None, None, false, None).unwrap()
        };

        // bytes=0-3 → 206 with the sliced body
        let mut req = request("GET");
        req.range = Some("bytes=0-3".to_string());
        let file = full_send(&req);
        assert_eq!(file.status, 206);
        assert_eq!(header(&file, "Content-Range"), "bytes 0-3/10");
        assert_eq!(header(&file, "Content-Length"), "4");
        assert_eq!(file.body, SendFileBody::File { path: path.clone(), offset: 0, length: 4 });

        // bytes=4- → 206 from offset 4
        let mut req = request("GET");
        req.range = Some("bytes=4-".to_string());
        let file = full_send(&req);
        assert_eq!(file.status, 206);
        assert_eq!(header(&file, "Content-Range"), "bytes 4-9/10");
        assert_eq!(file.body, SendFileBody::File { path: path.clone(), offset: 4, length: 6 });

        // bytes=-3 → the last 3 bytes
        let mut req = request("GET");
        req.range = Some("bytes=-3".to_string());
        let file = full_send(&req);
        assert_eq!(file.status, 206);
        assert_eq!(header(&file, "Content-Range"), "bytes 7-9/10");

        // unsatisfiable → 416
        let mut req = request("GET");
        req.range = Some("bytes=99-".to_string());
        let file = full_send(&req);
        assert_eq!(file.status, 416);
        assert_eq!(header(&file, "Content-Range"), "bytes */10");

        // malformed → 416
        let mut req = request("GET");
        req.range = Some("bytes=abc".to_string());
        let file = full_send(&req);
        assert_eq!(file.status, 416);

        // If-Range not matching the etag → the range is ignored
        let mut req = request("GET");
        req.range = Some("bytes=0-3".to_string());
        req.if_range = Some("\"different\"".to_string());
        let file = send_file(SendFileSource::Path(path.clone()), &req, None, false, None, true, Etag::Yes, None, None, false, None).unwrap();
        assert_eq!(file.status, 200);
        assert!(file.headers.get("Content-Range").is_none());

        // If-Range matching the etag → the range is applied
        let etagged = send_file(SendFileSource::Path(path.clone()), &request("GET"), None, false, None, true, Etag::Yes, None, None, false, None).unwrap();
        let mut req = request("GET");
        req.range = Some("bytes=0-3".to_string());
        req.if_range = Some(header(&etagged, "ETag").to_string());
        let file = send_file(SendFileSource::Path(path.clone()), &req, None, false, None, true, Etag::Yes, None, None, false, None).unwrap();
        assert_eq!(file.status, 206);

        // If-Range as a date not matching the Last-Modified → ignored
        let mut req = request("GET");
        req.range = Some("bytes=0-3".to_string());
        req.if_range = Some("Mon, 01 Jan 1990 00:00:00 GMT".to_string());
        let file = full_send(&req);
        assert_eq!(file.status, 200);

        // a range on an in-memory body is sliced
        let mut req = request("GET");
        req.range = Some("bytes=2-4".to_string());
        let file = send_file(
            SendFileSource::Bytes(content.as_bytes().to_vec()),
            &req,
            Some("text/plain"),
            false,
            None,
            true,
            Etag::No,
            None,
            None,
            false,
            None,
        )
        .unwrap();
        assert_eq!(file.status, 206);
        assert_eq!(file.body, SendFileBody::Bytes(b"234".to_vec()));
    }

    #[test]
    fn max_age_and_expires() {
        let (_dir, path) = write_temp_file("x");
        let file = send_file(SendFileSource::Path(path), &request("GET"), None, false, None, false, Etag::No, None, Some(3600), false, None).unwrap();
        assert_eq!(header(&file, "Cache-Control"), "public, max-age=3600");
        assert!(file.headers.contains_key("Expires"));

        // max_age=0 keeps no-cache
        let (_dir, path) = write_temp_file("x");
        let file = send_file(SendFileSource::Path(path), &request("GET"), None, false, None, false, Etag::No, None, Some(0), false, None).unwrap();
        assert_eq!(header(&file, "Cache-Control"), "no-cache, max-age=0");
    }

    #[test]
    fn x_sendfile() {
        let (_dir, path) = write_temp_file("x");
        let file = send_file(SendFileSource::Path(path.clone()), &request("GET"), None, false, None, true, Etag::Yes, None, None, true, None).unwrap();
        assert_eq!(header(&file, "X-Sendfile"), path.display().to_string());
        assert_eq!(file.body, SendFileBody::XSendFile(path));
    }

    #[test]
    fn last_modified_override() {
        let (_dir, path) = write_temp_file("x");
        let dt = NaiveDateTime::parse_from_str("2020-02-29 12:34:56", "%Y-%m-%d %H:%M:%S").unwrap();
        let file = send_file(SendFileSource::Path(path), &request("GET"), None, false, None, false, Etag::No, Some(dt), None, false, None).unwrap();
        assert_eq!(header(&file, "Last-Modified"), "Sat, 29 Feb 2020 12:34:56 GMT");
    }

    #[test]
    fn parse_range_header_cases() {
        for (value, want) in [
            ("bytes=0-3", Some(vec![(0, Some(4))])),
            ("bytes=4-", Some(vec![(4, None)])),
            ("bytes=-3", Some(vec![(-3, None)])),
            ("bytes=0-3,-2", Some(vec![(0, Some(4)), (-2, None)])),
            ("bytes=-0", None),
            ("bytes=5-3", None),
            ("bytes=abc", None),
            ("bytes=-500,0-3", None),
            ("", None),
            ("novalue", None),
        ] {
            let got = parse_range_header(Some(value)).map(|r| r.ranges);
            assert_eq!(got, want, "range {value:?}");
        }
        assert_eq!(parse_range_header(None), None);
    }

    #[test]
    fn parse_etags_cases() {
        let etags = parse_etags(Some("\"abc\", W/\"def\""));
        assert!(etags.contains("abc"));
        assert!(!etags.is_strong("def"));
        assert!(etags.contains_weak("def"));
        assert!(parse_etags(Some("*")).contains("anything"));
        // garbage without a comma breaks the parsing (like the Python source)
        assert!(parse_etags(Some("\"a\" and junk \"b\"")).is_empty());
        assert!(parse_etags(Some("\"a\", junk, \"b\"")).contains("b"));
        assert!(parse_etags(None).is_empty());
        assert!(parse_etags(Some("")).is_empty());
    }

    #[test]
    fn date_helpers() {
        let dt = NaiveDateTime::parse_from_str("2015-10-21 07:28:00", "%Y-%m-%d %H:%M:%S").unwrap();
        assert_eq!(http_date(dt), "Wed, 21 Oct 2015 07:28:00 GMT");
        assert_eq!(parse_date(Some("Wed, 21 Oct 2015 07:28:00 GMT")), Some(dt));
        assert_eq!(parse_date(Some("21 Oct 2015 07:28:00 GMT")), Some(dt));
        // RFC 850
        assert_eq!(
            parse_date(Some("Wednesday, 21-Oct-15 07:28:00 GMT")),
            NaiveDateTime::parse_from_str("2015-10-21 07:28:00", "%Y-%m-%d %H:%M:%S").ok()
        );
        assert_eq!(parse_date(Some("not a date")), None);
    }

    #[test]
    fn adler32_values() {
        assert_eq!(adler32(b""), 1);
        assert_eq!(adler32(b"a"), 0x00620062);
        assert_eq!(adler32(b"abc"), 0x024d0127);
        assert_eq!(adler32("Wikipedia".as_bytes()), 0x11E60398);
    }

    #[test]
    fn guess_type_cases() {
        for (name, type_, encoding) in [
            ("a.html", Some("text/html"), None),
            ("a.css", Some("text/css"), None),
            ("a.js", Some("text/javascript"), None),
            ("a.svg", Some("image/svg+xml"), None),
            ("a.png", Some("image/png"), None),
            ("a.pdf", Some("application/pdf"), None),
            ("a.tar.gz", Some("application/x-tar"), Some("gzip")),
            ("a.tgz", Some("application/x-tar"), Some("gzip")),
            ("a.gz", None, Some("gzip")),
            ("a.xyz", None, None),
            (".hidden", None, None),
        ] {
            let got = guess_type(name);
            assert_eq!(got.0, type_, "type of {name:?}");
            assert_eq!(got.1.as_deref(), encoding, "encoding of {name:?}");
        }
    }

    /// The values `odoo/_monkeypatches/mimetypes.py` registers through
    /// `mimetypes.add_type`: the font types older systems miss, and the
    /// `.svg` / `.js` / `.webp` values that can be wrong elsewhere.
    #[test]
    fn guess_type_monkeypatched_values() {
        assert_eq!(guess_type("font.woff").0, Some("application/font-woff"));
        assert_eq!(guess_type("font.eot").0, Some("application/vnd.ms-fontobject"));
        assert_eq!(guess_type("font.ttf").0, Some("application/x-font-ttf"));
        assert_eq!(guess_type("pic.webp").0, Some("image/webp"));
        assert_eq!(guess_type("logo.svg").0, Some("image/svg+xml"));
        assert_eq!(guess_type("script.js").0, Some("text/javascript"));
    }

    #[test]
    fn quote_helpers() {
        assert_eq!(quote_header_value("simple.txt"), "simple.txt");
        assert_eq!(quote_header_value("has space"), "\"has space\"");
        assert_eq!(quote_header_value(""), "\"\"");
        assert_eq!(quote_header_value("a\"b"), "\"a\\\"b\"");
        assert_eq!(url_quote("études"), "%C3%A9tudes");
        assert_eq!(url_quote("a b/c"), "a%20b%2Fc");
        assert_eq!(dump_options_header("attachment", &[("filename", "x y".to_string()), ("filename*", "UTF-8''x".to_string())]), "attachment; filename=\"x y\"; filename*=UTF-8''x");
    }
}
