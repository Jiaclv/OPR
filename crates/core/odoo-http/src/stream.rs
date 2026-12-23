//! Port of `odoo/http/stream.py` (unit: http-core).
//!
//! `Stream` sends the content of a file, an attachment or a binary field via
//! HTTP. The heavy lifting of `get_response` is `send_file` (werkzeug's,
//! vendored in Odoo); it is already ported in `odoo_tools::send_file` as a
//! pure-data result ([`odoo_tools::send_file::SendFile`]), which this module
//! converts to a [`Response`]: the `Range` support (the conditional-request
//! computation, the 206 slicing and the 304/412/416 statuses) lives there,
//! the port streams the file slice. The `url` type of `Stream` asks
//! `router::root().get_static_file` whether the URL targets a file of an
//! addon, like the Python constructor.

use std::path::PathBuf;
use std::time::UNIX_EPOCH;

use chrono::NaiveDateTime;
use http::header::{CACHE_CONTROL, CONTENT_LENGTH};
use http::{HeaderMap, HeaderName, HeaderValue};

use odoo::prelude::*;

use crate::requestlib::Request;
use crate::response::{Response, ResponseBody};

/// The cache duration for static content from the filesystem
/// (`STATIC_CACHE`).
pub const STATIC_CACHE: i64 = 60 * 60 * 24 * 7; // 1 week

/// The cache duration for content where the url uniquely identifies the
/// content, usually using a hash (`STATIC_CACHE_LONG`).
pub const STATIC_CACHE_LONG: i64 = 60 * 60 * 24 * 365; // 1 year

/// The default value of the `content_security_policy` argument of
/// `get_response` ("see also Application.set_csp()"). The port makes the
/// argument explicit; pass this constant for the Python default.
pub const DEFAULT_STREAM_CSP: &str = "default-src 'none'; form-action 'none'";

/// `content_disposition(filename, disposition_type='attachment')`: craft a
/// `Content-Disposition` header, see RFC 6266.
///
/// - `filename`: the name of the file, should that file be saved on disk by
///   the browser.
/// - `disposition_type`: tell the browser what to do with the file, either
///   `"attachment"` to save the file on disk, either `"inline"` to display
///   the file.
pub fn content_disposition(filename: &str, disposition_type: &str) -> OdooResult<String> {
    if disposition_type != "attachment" && disposition_type != "inline" {
        return Err(OdooError::internal(format!("Invalid disposition_type: {disposition_type:?}")));
    }
    // url_quote(filename, safe='', unsafe="()<>@,;:\"/[]?={}\\*'%") — RFC6266
    Ok(format!("{disposition_type}; filename*=UTF-8''{}", urlencoding::encode(filename)))
}

/// The `type` of a `Stream` (`type: Literal['data', 'path', 'url']`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StreamType {
    /// In-memory data.
    #[default]
    Data,
    /// A file on disk (an addon resource or a filestore file).
    Path,
    /// An external URL.
    Url,
}

/// `etag: str | Literal[True] = True`: `Auto` lets `send_file` compute the
/// etag, `Value` is an explicit etag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StreamEtag {
    /// `True`: compute the etag from the content.
    Auto,
    /// An explicit etag string.
    Value(String),
}

impl Default for StreamEtag {
    fn default() -> StreamEtag {
        StreamEtag::Auto
    }
}

/// Send the content of a file, an attachment or a binary field via HTTP.
///
/// This utility is safe, cache-aware and uses the best available streaming
/// strategy. Create a `Stream` via [`Stream::new`] or [`Stream::from_path`],
/// and generate the corresponding HTTP response via [`Stream::get_response`].
/// Instantiating the struct directly without using one of the dedicated
/// constructors is discouraged (the Python constructor validates its
/// arguments; a bare struct literal bypasses that).
#[derive(Clone, Debug, Default)]
pub struct Stream {
    /// `type`: where the content comes from.
    pub type_: StreamType,
    /// `data`: the content, for `StreamType::Data`.
    pub data: Option<Vec<u8>>,
    /// `path`: the file, for `StreamType::Path`.
    pub path: Option<PathBuf>,
    /// `url`: the external URL, for `StreamType::Url`.
    pub url: Option<String>,
    /// `mimetype`.
    pub mimetype: Option<String>,
    /// `as_attachment`.
    pub as_attachment: bool,
    /// `download_name`.
    pub download_name: Option<String>,
    /// `conditional`.
    pub conditional: bool,
    /// `etag`.
    pub etag: StreamEtag,
    /// `last_modified` (a timestamp in Python; a datetime here, the shape
    /// `send_file` consumes).
    pub last_modified: Option<NaiveDateTime>,
    /// `max_age`.
    pub max_age: Option<i64>,
    /// `immutable`.
    pub immutable: bool,
    /// `size`.
    pub size: Option<u64>,
    /// `public`.
    pub public: bool,
}

/// A part of a `Range` computation error message, mirroring the Python
/// asserts of `Stream.__init__`.
fn missing_attribute(type_: StreamType) -> OdooError {
    let name = match type_ {
        StreamType::Data => "data",
        StreamType::Path => "path",
        StreamType::Url => "url",
    };
    OdooError::internal(format!("Missing attribute '{name}' to Stream"))
}

impl Stream {
    /// `Stream(**kwargs)`: the Python constructor takes the fields as keyword
    /// arguments and asserts their coherence; the port takes the four
    /// content-defining ones and leaves the rest to the defaults / the
    /// public fields.
    pub fn new(
        type_: StreamType,
        data: Option<Vec<u8>>,
        path: Option<PathBuf>,
        url: Option<String>,
    ) -> OdooResult<Stream> {
        let mut stream = Stream { type_, data, path, url, conditional: true, etag: StreamEtag::Auto, ..Default::default() };
        let present = match stream.type_ {
            StreamType::Data => stream.data.is_some(),
            StreamType::Path => stream.path.is_some(),
            StreamType::Url => stream.url.is_some(),
        };
        if !present {
            return Err(missing_attribute(stream.type_));
        }
        if stream.type_ == StreamType::Url {
            // Python: `from .router import root; static_path = root.get_static_file(
            //     self.url, host=request.httprequest.environ.get('HTTP_HOST', ''))`
            // — when the URL targets a file of an addon, the stream becomes a
            // path stream (`self.__dict__.update(vars(static_stream))`: every
            // attribute is replaced).
            let host = crate::root::request_opt()
                .map(|request| request.header("host").unwrap_or_default())
                .unwrap_or_default();
            if let Some(static_path) =
                crate::router::root().get_static_file(stream.url.as_deref().unwrap_or_default(), &host)
            {
                stream = Stream::from_path(&static_path, &[], true)?;
            }
        }
        Ok(stream)
    }

    /// `from_path(path, filter_ext=(), public=False)`: create a `Stream` from
    /// an addon resource.
    ///
    /// - `path`: see `odoo.tools.file_path`
    /// - `filter_ext`: see `odoo.tools.file_path`
    /// - `public`: advertise the resource as being cachable by intermediate
    ///   proxies, otherwise only let the browser cache it.
    pub fn from_path(path: &str, filter_ext: &[&str], public: bool) -> OdooResult<Stream> {
        let path = odoo_tools::misc::paths::file_path(path, filter_ext, &[], true)?;
        let check = odoo_tools::misc::hash::adler32(path.to_string_lossy().as_bytes());
        let stat = std::fs::metadata(&path)
            .map_err(|e| OdooError::internal(format!("cannot stat {path:?}: {e}")))?;
        let mimetype =
            odoo_tools::send_file::guess_type(&path.to_string_lossy()).0.map(str::to_string);
        let download_name =
            path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        let mtime = stat
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs());
        let etag = format!("{}-{}-{}", mtime.unwrap_or(0), stat.len(), check);
        let last_modified = mtime
            .and_then(|secs| chrono::DateTime::from_timestamp(secs as i64, 0))
            .map(|dt| dt.naive_utc());
        Ok(Stream {
            type_: StreamType::Path,
            path: Some(path),
            mimetype,
            download_name: Some(download_name),
            etag: StreamEtag::Value(etag),
            last_modified,
            size: Some(stat.len()),
            public,
            conditional: true,
            ..Default::default()
        })
    }

    /// `read()`: get the stream content as bytes.
    pub fn read(&self) -> OdooResult<Vec<u8>> {
        if self.type_ == StreamType::Url {
            return Err(OdooError::internal("Cannot read an URL"));
        }
        if self.type_ == StreamType::Data {
            return Ok(self.data.clone().ok_or_else(|| missing_attribute(self.type_))?);
        }
        let path = self.path.as_ref().ok_or_else(|| missing_attribute(self.type_))?;
        std::fs::read(path).map_err(|e| OdooError::internal(format!("cannot read {path:?}: {e}")))
    }

    /// `get_response(as_attachment=None, immutable=None,
    /// content_security_policy="default-src 'none'; form-action 'none'")`:
    /// create the corresponding [`Response`] for the current stream.
    ///
    /// - `as_attachment`: indicate to the browser that it should offer to
    ///   save the file instead of displaying it.
    /// - `immutable`: add the `immutable` directive to the `Cache-Control`
    ///   response header, allowing intermediary proxies to aggressively cache
    ///   the response. This option also set the `max-age` directive to 1
    ///   year.
    /// - `content_security_policy`: optional value for the
    ///   `Content-Security-Policy` (CSP) header. This header is used by
    ///   browsers to allow/restrict the downloaded resource to itself perform
    ///   new http requests. By default CSP is set to
    ///   `"default-src 'none'; form-action 'none'"` which restricts all
    ///   requests; `None` disables the header.
    ///
    /// The Python `**send_file_kwargs` escape hatch has no equivalent (see
    /// the status file).
    pub async fn get_response(
        &self,
        req: &Request,
        as_attachment: Option<bool>,
        immutable: Option<bool>,
        content_security_policy: Option<&str>,
    ) -> OdooResult<Response> {
        if self.type_ == StreamType::Url {
            let url = self.url.as_deref().unwrap_or_default();
            if let Some(max_age) = self.max_age {
                let mut res = req.redirect(url, 302, false).await?;
                let value = HeaderValue::from_str(&format!("max-age={max_age}"))
                    .map_err(|e| OdooError::internal(format!("invalid Cache-Control value: {e}")))?;
                res.headers_mut().insert(CACHE_CONTROL, value);
                return Ok(res);
            }
            return req.redirect(url, 301, false).await;
        }

        let as_attachment = as_attachment.unwrap_or(self.as_attachment);
        let immutable = immutable.unwrap_or(self.immutable);

        let source = match self.type_ {
            StreamType::Data => {
                odoo_tools::send_file::SendFileSource::Bytes(self.read()?)
            }
            StreamType::Path => {
                odoo_tools::send_file::SendFileSource::Path(self.path.clone().ok_or_else(|| missing_attribute(self.type_))?)
            }
            StreamType::Url => unreachable!("handled above"),
        };

        // X-Sendfile: when enabled and the file is inside the filestore, let
        // the proxy serve it (`contextlib.suppress(ValueError)` in Python).
        let mut x_accel_redirect: Option<String> = None;
        let x_sendfile_enabled = odoo::config::config().x_sendfile;
        if x_sendfile_enabled {
            if let Some(path) = &self.path {
                let filestore = odoo::config::config().data_dir().join("filestore");
                if let Ok(fspath) = path.strip_prefix(&filestore) {
                    x_accel_redirect = Some(format!("/web/filestore/{}", fspath.to_string_lossy()));
                }
            }
        }

        let etag = match &self.etag {
            StreamEtag::Auto => odoo_tools::send_file::Etag::Yes,
            StreamEtag::Value(etag) => odoo_tools::send_file::Etag::Value(etag.clone()),
        };
        let max_age = if immutable { Some(STATIC_CACHE_LONG) } else { self.max_age };

        let sent = odoo_tools::send_file::send_file(
            source,
            &req.httprequest().send_file_request(),
            self.mimetype.as_deref(),
            as_attachment,
            self.download_name.as_deref(),
            self.conditional,
            etag,
            self.last_modified,
            max_age,
            x_accel_redirect.is_some(),
            None,
        )?;

        let mut response = Response::new(ResponseBody::Empty);
        response.set_status(sent.status);
        for (name, value) in &sent.headers {
            let name = HeaderName::try_from(name.as_str())
                .map_err(|e| OdooError::internal(format!("invalid header name {name:?}: {e}")))?;
            let value = HeaderValue::from_str(value)
                .map_err(|e| OdooError::internal(format!("invalid header value {value:?}: {e}")))?;
            response.headers_mut().insert(name, value);
        }

        match sent.body {
            odoo_tools::send_file::SendFileBody::File { path, offset, length } => {
                // Stream `length` bytes of the file starting at `offset`
                // (a Range response has a non-zero offset).
                use tokio::io::{AsyncReadExt, AsyncSeekExt};
                let mut file = tokio::fs::File::open(&path)
                    .await
                    .map_err(|e| OdooError::internal(format!("cannot open {path:?}: {e}")))?;
                if offset > 0 {
                    file.seek(std::io::SeekFrom::Start(offset)).await?;
                }
                let reader = file.take(length);
                response.set_data(ResponseBody::Stream(axum::body::Body::from_stream(
                    tokio_util::io::ReaderStream::new(reader),
                )));
            }
            odoo_tools::send_file::SendFileBody::Bytes(data) => {
                response.set_data(data);
            }
            odoo_tools::send_file::SendFileBody::XSendFile(_) => {
                // In case of X-Sendfile/X-Accel-Redirect, the body is empty,
                // yet werkzeug gives the length of the file. This makes NGINX
                // wait for content that'll never arrive.
                if let Some(target) = &x_accel_redirect {
                    let name = HeaderName::from_static("x-accel-redirect");
                    let value = HeaderValue::from_str(target)
                        .map_err(|e| OdooError::internal(format!("invalid X-Accel-Redirect: {e}")))?;
                    response.headers_mut().insert(name, value);
                    response.headers_mut().insert(CONTENT_LENGTH, HeaderValue::from_static("0"));
                }
            }
        }

        let value = HeaderValue::from_static("nosniff");
        response.headers_mut().insert(HeaderName::from_static("x-content-type-options"), value);

        if let Some(content_security_policy) = content_security_policy {
            let value = HeaderValue::from_str(content_security_policy)
                .map_err(|e| OdooError::internal(format!("invalid Content-Security-Policy: {e}")))?;
            response.headers_mut().insert(HeaderName::from_static("content-security-policy"), value);
        }

        let mut directives = parse_cache_control(response.headers());
        if self.public {
            if directives_max_age(&directives).unwrap_or(0) > 0 {
                set_directive(&mut directives, "public", None);
            }
        } else {
            // `res.cache_control.pop('public', ''); res.cache_control.private = True`
            directives.retain(|(name, _)| name != "public");
            set_directive(&mut directives, "private", None);
        }
        if immutable {
            // `res.cache_control['immutable'] = None` (None sets the directive)
            set_directive(&mut directives, "immutable", None);
        }
        let value = HeaderValue::from_str(&render_cache_control(&directives))
            .map_err(|e| OdooError::internal(format!("invalid Cache-Control value: {e}")))?;
        response.headers_mut().insert(CACHE_CONTROL, value);

        Ok(response)
    }
}

// ---------------------------------------------------------------------------
// Cache-Control header plumbing (the werkzeug `cache_control` attribute)
// ---------------------------------------------------------------------------

/// A `Cache-Control` header as the ordered `(directive, value)` pairs
/// werkzeug's `ResponseCacheControl` models.
fn parse_cache_control(headers: &HeaderMap) -> Vec<(String, Option<String>)> {
    let Some(value) = headers.get(CACHE_CONTROL).and_then(|v| v.to_str().ok()) else {
        return Vec::new();
    };
    value
        .split(',')
        .filter_map(|part| {
            let part = part.trim();
            if part.is_empty() {
                return None;
            }
            Some(match part.split_once('=') {
                Some((name, value)) => (name.trim().to_string(), Some(value.trim().to_string())),
                None => (part.to_string(), None),
            })
        })
        .collect()
}

/// `cache_control.max_age`.
fn directives_max_age(directives: &[(String, Option<String>)]) -> Option<i64> {
    directives.iter().find(|(name, _)| name == "max-age").and_then(|(_, value)| {
        value.as_deref().and_then(|value| value.trim().parse().ok())
    })
}

/// `cache_control[name] = value` (`None` sets the bare directive).
fn set_directive(directives: &mut Vec<(String, Option<String>)>, name: &str, value: Option<String>) {
    if let Some(entry) = directives.iter_mut().find(|(n, _)| n == name) {
        entry.1 = value;
    } else {
        directives.push((name.to_string(), value));
    }
}

/// The header value of the directives.
fn render_cache_control(directives: &[(String, Option<String>)]) -> String {
    directives
        .iter()
        .map(|(name, value)| match value {
            Some(value) => format!("{name}={value}"),
            None => name.clone(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::header::{CONTENT_TYPE, LOCATION};

    /// Write a test file into the unit's `target/` directory: `file_path`
    /// only accepts files under the addons paths or the root path, and the
    /// cargo working directory (the crate dir) is the fallback root path.
    fn temp_file(name: &str, content: &[u8]) -> PathBuf {
        let mut dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target");
        std::fs::create_dir_all(&dir).unwrap();
        dir.push(format!("{name}_{}", std::process::id()));
        std::fs::write(&dir, content).unwrap();
        dir
    }

    /// Same, keeping the extension at the end of the file name.
    fn temp_file_ext(name: &str, content: &[u8]) -> PathBuf {
        let mut dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target");
        std::fs::create_dir_all(&dir).unwrap();
        dir.push(format!("{name}_{}", std::process::id()));
        dir.set_extension("txt");
        std::fs::write(&dir, content).unwrap();
        dir
    }

    fn request_for(method: &str, uri: &str, headers: &[(&str, &str)]) -> Request {
        let mut builder = http::Request::builder().method(method).uri(uri);
        for (name, value) in headers {
            builder = builder.header(*name, *value);
        }
        Request::from_http(builder.body(bytes::Bytes::new()).unwrap(), None)
    }

    /// `content_disposition`, with the RFC 6266 quoting of the filename.
    #[test]
    fn test_content_disposition() {
        assert_eq!(
            content_disposition("a.pdf", "attachment").unwrap(),
            "attachment; filename*=UTF-8''a.pdf"
        );
        assert_eq!(
            content_disposition("r\u{e9}sum\u{e9} (1).txt", "inline").unwrap(),
            "inline; filename*=UTF-8''r%C3%A9sum%C3%A9%20%281%29.txt"
        );
        let err = content_disposition("a.pdf", "sideways").unwrap_err();
        assert!(err.to_string().contains("Invalid disposition_type"));
    }

    /// `Stream::new` validates the presence of the content attribute.
    #[test]
    fn test_stream_new_validates() {
        assert!(Stream::new(StreamType::Data, Some(b"hi".to_vec()), None, None).is_ok());
        let err = Stream::new(StreamType::Data, None, None, None).unwrap_err();
        assert!(err.to_string().contains("Missing attribute 'data'"), "{err}");
        let err = Stream::new(StreamType::Path, None, None, None).unwrap_err();
        assert!(err.to_string().contains("Missing attribute 'path'"), "{err}");
    }

    /// `read` on the three types.
    #[test]
    fn test_read() {
        let data = Stream::new(StreamType::Data, Some(b"hi".to_vec()), None, None).unwrap();
        assert_eq!(data.read().unwrap(), b"hi");

        let dir = temp_file_ext("odoo_stream_read_test", b"from disk");
        let stream = Stream::new(StreamType::Path, None, Some(dir.clone()), None).unwrap();
        assert_eq!(stream.read().unwrap(), b"from disk");
        std::fs::remove_file(&dir).ok();
    }

    /// `from_path` fills the metadata of the file.
    #[test]
    fn test_from_path() {
        let dir = temp_file_ext("odoo_stream_from_path", b"some content");
        let path = dir.to_string_lossy().to_string();

        let stream = Stream::from_path(&path, &[], false).unwrap();
        assert_eq!(stream.type_, StreamType::Path);
        assert_eq!(stream.mimetype.as_deref(), Some("text/plain"));
        assert_eq!(stream.download_name.as_deref(), Some(dir.file_name().unwrap().to_string_lossy().as_ref()));
        assert_eq!(stream.size, Some(12));
        assert!(!stream.public);
        // `etag = f'{int(stat.st_mtime)}-{stat.st_size}-{check}'`
        let etag = match &stream.etag {
            StreamEtag::Value(etag) => etag.clone(),
            StreamEtag::Auto => panic!("expected an explicit etag"),
        };
        let parts: Vec<&str> = etag.split('-').collect();
        assert_eq!(parts.len(), 3);
        assert_eq!(parts[1], "12");

        // filter_ext rejects other extensions, like `file_path`
        assert!(Stream::from_path(&path, &[".png"], false).is_err());

        std::fs::remove_file(&dir).ok();
    }

    /// `get_response` for in-memory data: mimetype, attachment name, CSP,
    /// nosniff, and the private cache-control of a non-public stream.
    #[tokio::test]
    async fn test_get_response_data() {
        let stream = Stream {
            type_: StreamType::Data,
            data: Some(b"<html></html>".to_vec()),
            mimetype: Some("text/html".to_string()),
            download_name: Some("page.html".to_string()),
            as_attachment: true,
            etag: StreamEtag::Value("etag-1".to_string()),
            public: false,
            conditional: true,
            ..Default::default()
        };
        let request = request_for("GET", "/x", &[]);
        let response = stream
            .get_response(&request, None, None, Some(DEFAULT_STREAM_CSP))
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let headers = response.headers();
        // send_file appends the charset to the text mimetypes, like werkzeug
        assert!(headers
            .get(CONTENT_TYPE)
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("text/html"));
        assert_eq!(headers.get(HeaderName::from_static("x-content-type-options")).unwrap(), "nosniff");
        assert_eq!(
            headers.get(HeaderName::from_static("content-security-policy")).unwrap(),
            DEFAULT_STREAM_CSP
        );
        assert_eq!(headers.get(HeaderName::from_static("x-sendfile")), None);
        // non-public: the 'private' directive, no 'public'
        let cache_control = headers.get(CACHE_CONTROL).unwrap().to_str().unwrap();
        assert!(cache_control.contains("private"), "{cache_control}");
        assert!(!cache_control.contains("public"), "{cache_control}");
        // the attachment name is quoted by send_file
        let disposition = headers.get(HeaderName::from_static("content-disposition")).unwrap().to_str().unwrap();
        assert!(disposition.contains("attachment"), "{disposition}");
        assert!(disposition.contains("page.html"), "{disposition}");
    }

    /// `Range` support: a satisfiable range answers 206 with the slice, an
    /// unsatisfiable one answers 416 (handled by odoo-tools' `send_file`).
    #[tokio::test]
    async fn test_get_response_range() {
        let content = b"0123456789";
        let dir = temp_file("odoo_stream_range", content);
        let stream = Stream::from_path(&dir.to_string_lossy(), &[], true).unwrap();

        let request = request_for("GET", "/x", &[("Range", "bytes=2-5")]);
        let response = stream.get_response(&request, None, None, None).await.unwrap();
        assert_eq!(response.status(), 206);
        let content_range = response
            .headers()
            .get(HeaderName::from_static("content-range"))
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        assert_eq!(content_range, "bytes 2-5/10");

        // an out-of-range request: 416
        let request = request_for("GET", "/x", &[("Range", "bytes=100-200")]);
        let response = stream.get_response(&request, None, None, None).await.unwrap();
        assert_eq!(response.status(), 416);

        // a suffix range: the last N bytes
        let request = request_for("GET", "/x", &[("Range", "bytes=-3")]);
        let response = stream.get_response(&request, None, None, None).await.unwrap();
        assert_eq!(response.status(), 206);
        let content_range = response
            .headers()
            .get(HeaderName::from_static("content-range"))
            .unwrap()
            .to_str()
            .unwrap();
        assert_eq!(content_range, "bytes 7-9/10");

        // public stream with a positive max-age: the 'public' directive
        let mut public_stream = stream.clone();
        public_stream.public = true;
        public_stream.max_age = Some(3600);
        let request = request_for("GET", "/x", &[]);
        let response = public_stream.get_response(&request, None, None, None).await.unwrap();
        let cache_control = response.headers().get(CACHE_CONTROL).unwrap().to_str().unwrap();
        assert!(cache_control.contains("public"), "{cache_control}");
        assert!(cache_control.contains("max-age=3600"), "{cache_control}");

        // immutable: one-year max-age and the immutable directive
        let mut immutable_stream = stream.clone();
        immutable_stream.public = true;
        immutable_stream.immutable = true;
        let response = immutable_stream.get_response(&request, None, None, None).await.unwrap();
        let cache_control = response.headers().get(CACHE_CONTROL).unwrap().to_str().unwrap();
        assert!(cache_control.contains("immutable"), "{cache_control}");
        assert!(cache_control.contains(&format!("max-age={STATIC_CACHE_LONG}")), "{cache_control}");

        std::fs::remove_file(&dir).ok();
    }

    /// A conditional request with a matching etag answers 304.
    #[tokio::test]
    async fn test_get_response_not_modified() {
        let content = b"0123456789";
        let dir = temp_file("odoo_stream_304", content);
        let stream = Stream::from_path(&dir.to_string_lossy(), &[], false).unwrap();
        let etag = match &stream.etag {
            StreamEtag::Value(etag) => format!("\"{etag}\""),
            StreamEtag::Auto => panic!("expected an explicit etag"),
        };
        let request = request_for("GET", "/x", &[("If-None-Match", &etag)]);
        let response = stream.get_response(&request, None, None, None).await.unwrap();
        assert_eq!(response.status(), 304);

        std::fs::remove_file(&dir).ok();
    }

    /// `get_response` for a URL: a redirect (301, or 302 with a max-age).
    #[tokio::test]
    async fn test_get_response_url() {
        // URL streams need the routing map to resolve addon files
        // (root.get_static_file); construct the fields directly to test the
        // redirect branch, which runs before it.
        let stream = Stream {
            type_: StreamType::Url,
            url: Some("https://odoo.com/logo.png".to_string()),
            ..Default::default()
        };
        let request = request_for("GET", "/x", &[]);
        let response = stream.get_response(&request, None, None, None).await.unwrap();
        assert_eq!(response.status(), 301);
        let location = response.headers().get(LOCATION).unwrap().to_str().unwrap();
        assert_eq!(location, "https://odoo.com/logo.png");

        let mut stream = stream.clone();
        stream.max_age = Some(60);
        let response = stream.get_response(&request, None, None, None).await.unwrap();
        assert_eq!(response.status(), 302);
        let cache_control = response.headers().get(CACHE_CONTROL).unwrap().to_str().unwrap();
        assert_eq!(cache_control, "max-age=60");
    }
}
