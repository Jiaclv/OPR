//! RFC 2822 message stand-in for `odoo/addons/base/models/ir_mail_server.py`
//! (unit base-ir-mail-server).
//!
//! The Python file builds and inspects `email.message.EmailMessage` objects
//! (with the module-level `email.policy.SMTP` monkey-patch). This module is
//! the port of that small slice of the Python `email` package:
//!
//! - an ordered header list (`msg[name] = value`, `msg.get(name)`,
//!   `del msg[name]`, `msg.replace_header(name, value)`);
//! - `set_content` / `add_alternative` / `add_attachment` (the three ways
//!   `_build_email__` fills the body), with the same `Content-Type`,
//!   `Content-Transfer-Encoding` and `MIME-Version` headers CPython adds;
//! - `as_string()` serialization with the `IdentificationFieldsNoFoldPolicy`
//!   rules: identification headers are never folded (in fact nothing is
//!   folded -- see the deviations in `porting/status/base-ir-mail-server.md`);
//!   non-ASCII display names and subjects become `=?utf-8?q?...?=`
//!   encoded-words, like CPython's SMTP policy;
//! - `parse()`: header-block parsing of raw message bytes (what
//!   `email.parser.BytesParser` gives `_prepare_email_message__`).
//!
//! Documented deviations from CPython: no folding at all (long headers stay
//! on one line, so `Subject` uses a single encoded-word), `base64` bodies are
//! wrapped at 76 columns like CPython but the message is not reflowed, and
//! non-ASCII characters in an address `addr-spec` are sent raw (UTF-8,
//! SMTPUTF8-style) instead of the `=?utf-8?b?...?=` trick CPython applies to
//! unparseable domains.

use odoo::prelude::*;

// The header sets of `IdentificationFieldsNoFoldPolicy` (ir_mail_server.py:57).
pub static RFC5322_IDENTIFICATION_HEADERS: [&str; 4] = ["message-id", "in-reply-to", "references", "resent-msg-id"];
pub static USER_DEFINED_HEADERS: [&str; 7] = ["bcc", "cc", "from", "reply-to", "subject", "to", "list-unsubscribe"];

/// `email.message.EmailMessage(policy=email.policy.SMTP)` as this file uses it:
/// headers in insertion order plus a body set by `set_content`,
/// `add_alternative` or `add_attachment`.
#[derive(Debug, Clone, Default)]
pub struct EmailMessage {
    headers: Vec<(String, String)>,
    body: Option<Body>,
}

#[derive(Debug, Clone)]
enum Body {
    /// `msg.set_content(...)`: the Content-Type / Content-Transfer-Encoding /
    /// MIME-Version headers are emitted at serialization time, after the user
    /// headers (CPython stores the content on the message itself).
    Single { content_type: String, transfer_encoding: String, payload: String },
    /// `msg.add_alternative(...)` / `msg.add_attachment(...)`: a multipart with
    /// a generated boundary.
    Multipart { subtype: String, boundary: String, parts: Vec<Part> },
    /// A parsed message: the headers were read, the body is kept verbatim
    /// (this is what `send_email` sends back on the wire).
    Raw(Vec<u8>),
}

/// One MIME part of a multipart body.
#[derive(Debug, Clone)]
struct Part {
    content_type: String,
    transfer_encoding: String,
    /// `Content-Disposition` (attachments only).
    disposition: Option<String>,
    /// `MIME-Version: 1.0` -- CPython adds it to every part it creates.
    mime_version: bool,
    payload: PartPayload,
}

#[derive(Debug, Clone)]
enum PartPayload {
    Text(String),
    Bytes(Vec<u8>),
    /// A nested `message/rfc822` part: the raw bytes are kept verbatim.
    Message(Vec<u8>),
}

impl EmailMessage {
    /// `EmailMessage(policy=email.policy.SMTP)`.
    pub fn new() -> EmailMessage {
        EmailMessage { headers: Vec::new(), body: None }
    }

    // ----------------------------------------------------------
    // Headers
    // ----------------------------------------------------------

    fn header_index(&self, name: &str) -> Option<usize> {
        self.headers.iter().position(|(n, _)| n.eq_ignore_ascii_case(name))
    }

    /// `msg[name] = value`: appends a header (Python may create duplicates;
    /// `_build_email__` does not rely on that).
    pub fn set(&mut self, name: impl Into<String>, value: impl Into<String>) {
        self.headers.push((name.into(), value.into()));
    }

    /// `msg.get(name)` / `msg[name]`: the first value, `None` when missing.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.header_index(name).map(|i| self.headers[i].1.as_str())
    }

    /// `msg.get(name) or ''`: the first value as `&str`, `""` when missing.
    pub fn get_or_empty(&self, name: &str) -> &str {
        self.get(name).unwrap_or("")
    }

    /// `del msg[name]`: removes every occurrence (Python semantics).
    pub fn del(&mut self, name: &str) {
        self.headers.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
    }

    /// `msg.replace_header(name, value)`: replaces the first occurrence;
    /// raises `KeyError` (`OdooError::internal`) when the header is absent.
    pub fn replace_header(&mut self, name: &str, value: impl Into<String>) -> OdooResult<()> {
        match self.header_index(name) {
            Some(index) => {
                self.headers[index].1 = value.into();
                Ok(())
            }
            None => Err(OdooError::internal(format!("Header not found: {name}"))),
        }
    }

    /// `msg.add_header(name, value)`: appends, ignoring an existing header.
    pub fn add_header(&mut self, name: impl Into<String>, value: impl Into<String>) {
        self.set(name, value);
    }

    /// Whether a `MIME-Version` header is present (the multipart serializer
    /// adds one when the caller has not, like CPython).
    fn has_mime_version(&self) -> bool {
        self.headers.iter().any(|(n, _)| n.eq_ignore_ascii_case("mime-version"))
    }

    // ----------------------------------------------------------
    // Body (set_content / add_alternative / add_attachment)
    // ----------------------------------------------------------

    /// `msg.set_content(content, subtype=subtype, charset='utf-8')`:
    /// the trailing newline CPython appends, and the Content-Transfer-Encoding
    /// it picks (7bit for short ASCII text, quoted-printable for long lines,
    /// base64 as soon as the text is not ASCII).
    pub fn set_content(&mut self, content: &str, subtype: &str) {
        let payload = append_newline(content);
        self.body = Some(Body::Single {
            content_type: format!("text/{subtype}; charset=\"utf-8\""),
            transfer_encoding: transfer_encoding_of(&payload),
            payload,
        });
    }

    /// `msg.add_alternative(content, subtype=..., charset='utf-8')`: makes the
    /// message a `multipart/alternative`, appending a part.
    pub fn add_alternative(&mut self, content: &str, subtype: &str) {
        let payload = append_newline(content);
        let part = Part {
            content_type: format!("text/{subtype}; charset=\"utf-8\""),
            transfer_encoding: transfer_encoding_of(&payload),
            disposition: None,
            mime_version: true,
            payload: PartPayload::Text(payload),
        };
        match &mut self.body {
            Some(Body::Multipart { subtype: existing, parts, .. }) if existing == "alternative" => parts.push(part),
            // A message that already has content is wrapped: the existing part
            // becomes the first alternative (Odoo never hits this path --
            // `_build_email__` uses set_content xor add_alternative).
            _ => {
                self.body = Some(Body::Multipart {
                    subtype: "alternative".to_string(),
                    boundary: make_boundary(),
                    parts: vec![part],
                });
            }
        }
    }

    /// `msg.add_attachment(content, maintype, subtype, filename=fname)`.
    pub fn add_attachment(&mut self, content: &[u8], maintype: &str, subtype: &str, filename: &str) {
        self.add_part(Part {
            content_type: format!("{maintype}/{subtype}"),
            transfer_encoding: "base64".to_string(),
            disposition: Some(format!("attachment; filename=\"{}\"", escape_quoted_string(filename))),
            mime_version: true,
            payload: PartPayload::Bytes(content.to_vec()),
        }, "mixed");
    }

    /// `msg.add_attachment(BytesParser().parsebytes(content), filename=fname)`
    /// for `message/rfc822` attachments: the raw bytes are kept verbatim.
    pub fn add_attachment_message(&mut self, content: &[u8], filename: &str) {
        self.add_part(Part {
            content_type: "message/rfc822".to_string(),
            transfer_encoding: "8bit".to_string(),
            disposition: Some(format!("attachment; filename=\"{}\"", escape_quoted_string(filename))),
            mime_version: true,
            payload: PartPayload::Message(content.to_vec()),
        }, "mixed");
    }

    /// Wrap the current body into a `multipart/<wrapper>` and add the part.
    fn add_part(&mut self, part: Part, wrapper: &str) {
        match &mut self.body {
            Some(Body::Multipart { subtype, parts, .. }) if subtype == wrapper => parts.push(part),
            Some(body) => {
                let previous = std::mem::replace(body, Body::Multipart {
                    subtype: wrapper.to_string(),
                    boundary: make_boundary(),
                    parts: Vec::new(),
                });
                let Body::Multipart { parts, .. } = body else { unreachable!("just replaced") };
                if let Some(previous_part) = single_body_part(&previous) {
                    parts.push(previous_part);
                }
                parts.push(part);
            }
            None => {
                self.body = Some(Body::Multipart {
                    subtype: wrapper.to_string(),
                    boundary: make_boundary(),
                    parts: vec![part],
                });
            }
        }
    }

    // ----------------------------------------------------------
    // Serialization (as_string) and parsing
    // ----------------------------------------------------------

    /// `msg.as_string()`: the RFC 2822 form, CRLF line endings (`policy.SMTP`
    /// uses `\r\n`).
    pub fn as_string(&self) -> String {
        let mut out = String::new();
        for (name, value) in &self.headers {
            out.push_str(&format!("{}: {}\r\n", name, encode_header_value(name, value)));
        }
        match &self.body {
            None => out.push_str("\r\n"),
            Some(Body::Raw(raw)) => {
                out.push_str("\r\n");
                out.push_str(&normalize_newlines(&String::from_utf8_lossy(raw)));
            }
            Some(Body::Single { content_type, transfer_encoding, payload }) => {
                // CPython's set_content puts MIME-Version *after* the
                // Content-Type / Content-Transfer-Encoding pair
                out.push_str(&format!("Content-Type: {content_type}\r\n"));
                out.push_str(&format!("Content-Transfer-Encoding: {transfer_encoding}\r\n"));
                if !self.has_mime_version() {
                    out.push_str("MIME-Version: 1.0\r\n");
                }
                out.push_str("\r\n");
                out.push_str(&render_text_payload(transfer_encoding, payload));
            }
            Some(Body::Multipart { subtype, boundary, parts }) => {
                if !self.has_mime_version() {
                    out.push_str("MIME-Version: 1.0\r\n");
                }
                out.push_str(&format!("Content-Type: multipart/{subtype}; boundary=\"{boundary}\"\r\n"));
                out.push_str("\r\n");
                for (i, part) in parts.iter().enumerate() {
                    out.push_str(&format!("--{boundary}\r\n"));
                    out.push_str(&part.as_string());
                    if i + 1 < parts.len() {
                        out.push_str("\r\n");
                    }
                }
                out.push_str(&format!("\r\n--{boundary}--\r\n"));
            }
        }
        out
    }

    /// `msg.as_string().encode()`.
    pub fn as_bytes(&self) -> Vec<u8> {
        self.as_string().into_bytes()
    }

    /// `email.parser.BytesParser().parsebytes(raw)` (header-level only): the
    /// headers are read, the body is kept as raw bytes.
    pub fn parse(raw: &[u8]) -> EmailMessage {
        let text = String::from_utf8_lossy(raw);
        let (header_block, body) = match find_blank_line(&text) {
            Some(index) => (&text[..index.start], &text[index.end..]),
            None => (text.as_ref(), ""),
        };
        let mut headers = Vec::new();
        let mut current: Option<(String, String)> = None;
        for line in header_block.split('\n') {
            let line = line.trim_end_matches('\r');
            if line.starts_with(' ') || line.starts_with('\t') {
                if let Some((_, value)) = current.as_mut() {
                    // unfold: the line break is dropped, the leading WSP kept
                    value.push_str(line);
                }
                continue;
            }
            if let Some(pair) = current.take() {
                headers.push(pair);
            }
            current = match line.find(':') {
                Some(colon) => Some((line[..colon].to_string(), line[colon + 1..].trim_start().to_string())),
                None => None,
            };
        }
        if let Some(pair) = current.take() {
            headers.push(pair);
        }
        EmailMessage { headers, body: Some(Body::Raw(body.as_bytes().to_vec())) }
    }

    // ----------------------------------------------------------
    // Walking (what the tests do with msg.walk() / iter_attachments())
    // ----------------------------------------------------------

    /// Every MIME part of the message, depth first (`msg.walk()`), as
    /// `(content_type, payload)` pairs; container parts are skipped like the
    /// Python tests do for `multipart/*`.
    pub fn walk_parts(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        match &self.body {
            Some(Body::Single { content_type, payload, .. }) => {
                out.push((content_type.clone(), payload.clone()));
            }
            Some(Body::Multipart { parts, .. }) => {
                for part in parts {
                    part.walk(&mut out);
                }
            }
            _ => {}
        }
        out
    }

    /// The plain-text alternative, if any (a `text/plain` part with content).
    pub fn plain_text_payload(&self) -> Option<String> {
        self.walk_parts()
            .into_iter()
            .find(|(content_type, payload)| content_type.starts_with("text/plain") && !payload.is_empty())
            .map(|(_, payload)| payload)
    }
}

impl Part {
    fn as_string(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!("Content-Type: {}\r\n", self.content_type));
        out.push_str(&format!("Content-Transfer-Encoding: {}\r\n", self.transfer_encoding));
        if let Some(disposition) = &self.disposition {
            out.push_str(&format!("Content-Disposition: {disposition}\r\n"));
        }
        if self.mime_version {
            out.push_str("MIME-Version: 1.0\r\n");
        }
        out.push_str("\r\n");
        match &self.payload {
            PartPayload::Text(payload) => out.push_str(&render_text_payload(&self.transfer_encoding, payload)),
            PartPayload::Bytes(content) => out.push_str(&base64_wrap(content)),
            PartPayload::Message(raw) => out.push_str(&normalize_newlines(&String::from_utf8_lossy(raw))),
        }
        out
    }

    fn walk(&self, out: &mut Vec<(String, String)>) {
        let content_type = self.content_type.clone();
        match &self.payload {
            PartPayload::Text(payload) => out.push((content_type, payload.clone())),
            PartPayload::Bytes(content) => {
                out.push((content_type, String::from_utf8_lossy(content).into_owned()));
            }
            PartPayload::Message(raw) => {
                out.push((content_type, String::from_utf8_lossy(raw).into_owned()));
            }
        }
    }
}

/// The `Part` standing for a previous single body (`Single`), when wrapping it
/// into a multipart. Note the Content-Type / Transfer-Encoding move onto the
/// part but the MIME-Version stays on the envelope (CPython does the same).
fn single_body_part(body: &Body) -> Option<Part> {
    match body {
        Body::Single { content_type, transfer_encoding, payload } => Some(Part {
            content_type: content_type.clone(),
            transfer_encoding: transfer_encoding.clone(),
            disposition: None,
            mime_version: false,
            payload: PartPayload::Text(payload.clone()),
        }),
        Body::Raw(raw) => Some(Part {
            content_type: "text/plain".to_string(),
            transfer_encoding: "8bit".to_string(),
            disposition: None,
            mime_version: false,
            payload: PartPayload::Message(raw.clone()),
        }),
        Body::Multipart { .. } => None,
    }
}

// ----------------------------------------------------------
// Header value encoding (the email.policy.SMTP rules we keep)
// ----------------------------------------------------------

/// Address headers whose display names are RFC 2047 encoded.
fn is_address_header(name: &str) -> bool {
    ["from", "to", "cc", "bcc", "reply-to"].iter().any(|n| n.eq_ignore_ascii_case(name))
}

/// `email.policy.SMTP` serialization of a header value: non-ASCII display
/// names of address headers and non-ASCII subjects become `=?utf-8?q?...?=`
/// encoded-words; everything else (identification headers notably) is kept
/// verbatim and never folded.
pub fn encode_header_value(name: &str, value: &str) -> String {
    if !value.chars().any(|c| c as u32 > 127) {
        return value.to_string();
    }
    if name.eq_ignore_ascii_case("subject") {
        return format!("=?utf-8?q?{}?=", q_encode(value.as_bytes()));
    }
    if is_address_header(name) {
        return split_address_list(value)
            .iter()
            .map(|address| encode_address(address))
            .collect::<Vec<_>>()
            .join(", ");
    }
    value.to_string()
}

/// Encode one element of an address list: `'"Joé Doe" <joe@example.com>'`
/// becomes `=?utf-8?q?Jo=C3=A9?= Doe <joe@example.com>` -- the display name is
/// unquoted, its non-ASCII runs become encoded-words, the addr-spec is kept.
fn encode_address(address: &str) -> String {
    let Some(angle) = address.rfind('<') else {
        return address.to_string();
    };
    let (name, addr_spec) = (&address[..angle], &address[angle..]);
    let name = name.trim();
    let name = name.strip_prefix('"').and_then(|n| n.strip_suffix('"')).unwrap_or(name);
    if !name.chars().any(|c| c as u32 > 127) {
        return address.to_string();
    }
    format!("{} {}", encode_display_name(name), addr_spec.trim_end())
}

/// Split a display name into space-separated words; every word containing
/// non-ASCII becomes a `=?utf-8?q?...?=`, the ASCII words stay plain -- the
/// word-level rule of CPython (`'Joé Doe'` → `'=?utf-8?q?Jo=C3=A9?= Doe'`).
/// Deviation: CPython merges consecutive non-ASCII words into a single base64
/// encoded-word; here each word gets its own encoded-word.
fn encode_display_name(name: &str) -> String {
    let mut out = String::new();
    let mut pending_space = "";
    for word in name.split(' ') {
        if word.is_empty() {
            out.push(' ');
            continue;
        }
        if word.chars().any(|c| c as u32 > 127) {
            out.push_str(pending_space);
            out.push_str(&format!("=?utf-8?q?{}?=", q_encode(word.as_bytes())));
        } else {
            out.push_str(pending_space);
            out.push_str(word);
        }
        pending_space = " ";
    }
    out
}

/// Split an address list on commas that are outside quotes and angle brackets.
fn split_address_list(value: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut depth = 0i32;
    for c in value.chars() {
        match c {
            '"' => {
                in_quotes = !in_quotes;
                current.push(c);
            }
            '<' if !in_quotes => {
                depth += 1;
                current.push(c);
            }
            '>' if !in_quotes => {
                depth -= 1;
                current.push(c);
            }
            ',' if !in_quotes && depth == 0 => {
                out.push(current.trim().to_string());
                current = String::new();
            }
            _ => current.push(c),
        }
    }
    if !current.trim().is_empty() {
        out.push(current.trim().to_string());
    }
    out
}

/// RFC 2047 "Q" encoding of UTF-8 bytes (spaces become underscores).
fn q_encode(bytes: &[u8]) -> String {
    let mut out = String::new();
    for b in bytes {
        match b {
            b' ' => out.push('_'),
            0x21..=0x7e if ![b'"', b'?', b'=', b'_'].contains(b) => out.push(*b as char),
            _ => out.push_str(&format!("={b:02X}")),
        }
    }
    out
}

/// Escape a filename for a `filename="..."` parameter (backslashes and
/// quotes, like CPython's `_params_encoder`).
fn escape_quoted_string(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

// ----------------------------------------------------------
// Content-Transfer-Encoding
// ----------------------------------------------------------

/// CPython's choice for utf-8 text: `7bit` for short ASCII, base64 as soon as
/// the text is not ASCII, quoted-printable for ASCII with overlong lines.
fn transfer_encoding_of(payload: &str) -> String {
    if payload.is_ascii() {
        if payload.lines().all(|line| line.len() <= 998) {
            "7bit".to_string()
        } else {
            "quoted-printable".to_string()
        }
    } else {
        "base64".to_string()
    }
}

/// Base64 with 76-column wrapping (CPython's `body_encode`).
fn base64_wrap(content: &[u8]) -> String {
    let encoded = odoo_orm::fields_binary::base64_encode(content);
    let mut out = String::new();
    for chunk in encoded.as_bytes().chunks(76) {
        out.push_str(std::str::from_utf8(chunk).unwrap_or_default());
        out.push_str("\r\n");
    }
    out
}

/// A text payload as its Content-Transfer-Encoding wants it on the wire
/// (CPython applies the encoding at serialization time).
fn render_text_payload(transfer_encoding: &str, payload: &str) -> String {
    match transfer_encoding {
        "base64" => base64_wrap(payload.as_bytes()),
        "quoted-printable" => quoted_printable(payload),
        _ => normalize_newlines(payload),
    }
}

/// Minimal quoted-printable encoding: `=` and non-printable bytes escaped,
/// lines softly broken at 75 characters (RFC 2045). Text bodies keep their
/// `\r\n` line endings.
fn quoted_printable(payload: &str) -> String {
    let mut encoded = String::new();
    for b in payload.as_bytes() {
        match b {
            b'\r' | b'\n' => encoded.push(*b as char),
            b'=' => encoded.push_str("=3D"),
            // printable ASCII travels raw (space and tab included)
            0x20..=0x7e => encoded.push(*b as char),
            _ => encoded.push_str(&format!("={b:02X}")),
        }
    }
    let mut out = String::new();
    for line in encoded.split('\n') {
        let line = line.trim_end_matches('\r');
        let mut line_out = String::new();
        for c in line.chars() {
            if line_out.len() + c.len_utf8() >= 75 {
                line_out.push('=');
                line_out.push_str("\r\n");
            }
            line_out.push(c);
        }
        out.push_str(&line_out);
        out.push_str("\r\n");
    }
    out
}

// ----------------------------------------------------------
// Small helpers
// ----------------------------------------------------------

/// CPython's `set_content`/`add_alternative` append a newline when missing.
fn append_newline(content: &str) -> String {
    let mut payload = content.to_string();
    if !payload.ends_with('\n') {
        payload.push('\n');
    }
    payload
}

/// `\n` line endings become `\r\n` (`policy.SMTP(linesep='\r\n')`).
fn normalize_newlines(text: &str) -> String {
    let unified = text.replace("\r\n", "\n");
    unified.replace('\n', "\r\n")
}

/// The blank line separating the header block from the body.
fn find_blank_line(text: &str) -> Option<std::ops::Range<usize>> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i + 1 < bytes.len() {
        if bytes[i] == b'\n' && bytes[i + 1] == b'\n' {
            return Some(i..i + 2);
        }
        if bytes[i] == b'\r' && bytes.get(i + 1) == Some(&b'\n') && bytes.get(i + 2) == Some(&b'\r') && bytes.get(i + 3) == Some(&b'\n') {
            return Some(i..i + 4);
        }
        i += 1;
    }
    None
}

/// A `===============<18 digits>==` boundary like `email.generator`.
fn make_boundary() -> String {
    format!("==============={}==", random_digits(18))
}

/// N random decimal digits (Python's `random.randrange` stand-in: std-only,
/// seeded from the OS through `RandomState`).
pub fn random_digits(n: usize) -> String {
    let mut digits = String::with_capacity(n);
    while digits.len() < n {
        let value = random_u64();
        for c in value.to_string().chars() {
            if digits.len() < n {
                digits.push(c);
            }
        }
    }
    digits
}

/// `os.urandom`-backed random integer stand-in (std-only, seeded from the OS
/// through `RandomState`).
pub fn random_u64() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    std::collections::hash_map::RandomState::new().build_hasher().finish()
}

/// `email.utils.make_msgid()` (CPython 3.13 shape):
/// `<{time*100}.{pid}.{random}@{fqdn}>`. The host name comes from the
/// environment (`COMPUTERNAME` / `HOSTNAME`), `localhost` as fallback --
/// Python uses `socket.getfqdn()`.
pub fn make_msgid() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    let hostname = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "localhost".to_string());
    format!("<{:.0}.{}.{}@{hostname}>", now * 100.0, std::process::id(), random_u64())
}

/// RFC 2822 date (`msg['Date'] = datetime.datetime.utcnow()`), e.g.
/// `Mon, 21 Dec 2026 13:29:53 -0000`.
pub fn rfc2822_now() -> String {
    chrono::Utc::now().format("%a, %d %b %Y %H:%M:%S -0000").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn simple_message() -> EmailMessage {
        let mut msg = EmailMessage::new();
        msg.set("From", "a@example.com");
        msg.set("To", "b@example.com");
        msg
    }

    #[test]
    fn test_set_content_wire_format() {
        // CPython: 'From: a@example.com\r\nTo: b@example.com\r\nSubject: Sub\r\n'
        //          'Content-Type: text/plain; charset="utf-8"\r\n'
        //          'Content-Transfer-Encoding: 7bit\r\nMIME-Version: 1.0\r\n\r\ncontent\r\n'
        let mut msg = EmailMessage::new();
        msg.set("From", "a@example.com");
        msg.set("To", "b@example.com");
        msg.set("Subject", "Sub");
        msg.set_content("content", "plain");
        assert_eq!(
            msg.as_string(),
            "From: a@example.com\r\nTo: b@example.com\r\nSubject: Sub\r\n\
             Content-Type: text/plain; charset=\"utf-8\"\r\n\
             Content-Transfer-Encoding: 7bit\r\n\
             MIME-Version: 1.0\r\n\
             \r\ncontent\r\n"
        );
    }

    #[test]
    fn test_two_alternatives_wire_format() {
        // CPython: single multipart/alternative; the boundary appears 4 times
        // (Content-Type + 2 separators + closing), MIME-Version 3 times
        // (envelope + 2 parts), text/plain before text/html.
        let mut msg = EmailMessage::new();
        msg.set("MIME-Version", "1.0");
        msg.add_alternative("plain text", "plain");
        msg.add_alternative("<p>html text</p>", "html");
        let wire = msg.as_string();
        assert_eq!(wire.matches("===============").count(), 4);
        assert_eq!(wire.matches("MIME-Version: 1.0").count(), 3);
        assert!(wire.find("text/html").unwrap() > wire.find("text/plain").unwrap());
        assert!(wire.contains("Content-Type: multipart/alternative; boundary=\"==============="));
        assert!(wire.contains("\r\n\r\nplain text\r\n\r\n--==============="));
        assert!(wire.ends_with("--\r\n"));
    }

    #[test]
    fn test_identification_headers_not_folded() {
        // test_bpo_34424_35805: long Message-Id / References must stay on one
        // line and display names with non-ASCII must be RFC 2047 encoded.
        let mut msg = EmailMessage::new();
        msg.set("From", "\"Joé Doe\" <joe@example.com>");
        msg.set("To", "\"Joé Doe\" <joe@example.com>");
        msg.set(
            "Message-Id",
            "<929227342217024.1596730490.324691772460938-example-30661-some.reference@test-123.example.com>",
        );
        msg.set(
            "References",
            "<345227342212345.1596730777.324691772483620-example-30453-other.reference@test-123.example.com>",
        );
        assert_eq!(
            msg.as_string(),
            "From: =?utf-8?q?Jo=C3=A9?= Doe <joe@example.com>\r\n\
             To: =?utf-8?q?Jo=C3=A9?= Doe <joe@example.com>\r\n\
             Message-Id: <929227342217024.1596730490.324691772460938-example-30661-some.reference@test-123.example.com>\r\n\
             References: <345227342212345.1596730777.324691772483620-example-30453-other.reference@test-123.example.com>\r\n\
             \r\n"
        );
    }

    #[test]
    fn test_header_encoding_subject_and_addresses() {
        assert_eq!(encode_header_value("Subject", "café"), "=?utf-8?q?caf=C3=A9?=");
        assert_eq!(encode_header_value("Subject", "plain"), "plain");
        // ASCII address values are kept verbatim (no reformatting)
        assert_eq!(encode_header_value("From", "\"Joe Doe\" <joe@example.com>"), "\"Joe Doe\" <joe@example.com>");
        assert_eq!(
            encode_header_value("To", "\"Joé\" <a@x.com>, \"Bob\" <b@x.com>"),
            "=?utf-8?q?Jo=C3=A9?= <a@x.com>, \"Bob\" <b@x.com>"
        );
    }

    #[test]
    fn test_header_operations() {
        let mut msg = EmailMessage::new();
        msg.set("Reply-To", "old@example.com");
        msg.set("Cc", "a@x.com");
        assert_eq!(msg.get("reply-to"), Some("old@example.com")); // case-insensitive
        assert_eq!(msg.get_or_empty("X-Nothing"), "");
        msg.del("Reply-To");
        assert_eq!(msg.get("Reply-To"), None);
        // replace_header on a missing header is KeyError (internal error here)
        let err = msg.replace_header("Reply-To", "x").unwrap_err();
        assert!(err.to_string().contains("Header not found"));
        msg.add_header("Cc", "a@x.com");
        msg.set("Cc", "b@x.com");
        assert_eq!(msg.get("Cc"), Some("a@x.com")); // first value wins
    }

    #[test]
    fn test_attachments_wire_format() {
        // CPython: multipart/mixed; the set_content body part has no
        // Content-Disposition and no MIME-Version; attachments carry
        // Content-Disposition, MIME-Version and a base64 body.
        let mut msg = simple_message();
        msg.set_content("body", "plain");
        msg.add_attachment(b"hello", "text", "plain", "a.txt");
        msg.add_attachment_message(
            b"From: user@example.com\nTo: user2@example.com\nSubject: Test Email\n\nThis is a test email.",
            "test.eml",
        );
        let wire = msg.as_string();
        assert!(wire.contains("Content-Type: multipart/mixed; boundary=\"==============="));
        assert!(wire.contains("Content-Transfer-Encoding: base64\r\nContent-Disposition: attachment; filename=\"a.txt\"\r\nMIME-Version: 1.0\r\n\r\naGVsbG8="));
        assert!(wire.contains("Content-Type: message/rfc822\r\nContent-Transfer-Encoding: 8bit\r\nContent-Disposition: attachment; filename=\"test.eml\""));
        // rfc822 attachments keep their raw content
        assert!(wire.contains("This is a test email."));
        // the body part is first and bare
        let body_part_start = wire.find("\r\n\r\n--").unwrap() + 4;
        let first_part = &wire[body_part_start..];
        assert!(first_part.starts_with(&format!("--===============")));
        assert!(first_part.contains("Content-Type: text/plain; charset=\"utf-8\"\r\nContent-Transfer-Encoding: 7bit\r\n\r\nbody\r\n"));
    }

    #[test]
    fn test_transfer_encoding_choices() {
        let mut ascii = EmailMessage::new();
        ascii.set_content("content", "plain");
        let Some(Body::Single { transfer_encoding, .. }) = &ascii.body else { panic!("single body expected") };
        assert_eq!(transfer_encoding, "7bit");

        let mut non_ascii = EmailMessage::new();
        non_ascii.set_content("c\u{e9} la vie", "plain");
        let Some(Body::Single { transfer_encoding, .. }) = &non_ascii.body else { panic!("single body expected") };
        assert_eq!(transfer_encoding, "base64");

        let mut long_lines = EmailMessage::new();
        long_lines.set_content("x".repeat(5000).as_str(), "html");
        let Some(Body::Single { transfer_encoding, .. }) = &long_lines.body else { panic!("single body expected") };
        assert_eq!(transfer_encoding, "quoted-printable");
    }

    #[test]
    fn test_parse_keeps_headers_and_raw_body() {
        let raw = b"From: a@example.com\r\nTo: b@example.com\r\nCc: c@x.com\r\n\r\nbody\r\n";
        let msg = EmailMessage::parse(raw);
        assert_eq!(msg.get("From"), Some("a@example.com"));
        assert_eq!(msg.get("to"), Some("b@example.com"));
        assert_eq!(msg.get("Cc"), Some("c@x.com"));
        // del + re-serialize keeps the body verbatim
        let mut msg = msg;
        msg.del("Cc");
        assert_eq!(msg.as_string(), "From: a@example.com\r\nTo: b@example.com\r\n\r\nbody\r\n");
    }

    #[test]
    fn test_walk_parts_finds_plain_alternative() {
        let mut msg = EmailMessage::new();
        msg.set("From", "a@example.com");
        msg.set_content("<p>content</p>", "html");
        let mut msg2 = EmailMessage::new();
        msg2.add_alternative("content\n", "plain");
        msg2.add_alternative("<p>content</p>", "html");
        assert_eq!(msg2.plain_text_payload().map(|p| p.trim_end_matches('\n').to_string()), Some("content".to_string()));
        let _ = msg;
    }

    #[test]
    fn test_make_msgid_shape() {
        let msgid = make_msgid();
        assert!(msgid.starts_with('<') && msgid.ends_with('>'), "{msgid}");
        assert_eq!(msgid.matches('.').count() + msgid.matches('@').count() >= 2, true, "{msgid}");
    }

    #[test]
    fn test_make_boundary_shape() {
        let boundary = make_boundary();
        assert!(boundary.starts_with("===============") && boundary.ends_with("=="));
        let digits = boundary.trim_start_matches('=').trim_end_matches('=');
        assert_eq!(digits.len(), 18);
        assert!(digits.chars().all(|c| c.is_ascii_digit()));
    }

    #[test]
    fn test_rfc2822_now_shape() {
        let now = rfc2822_now();
        // e.g. 'Mon, 21 Dec 2026 13:29:53 -0000'
        let re = regex::Regex::new(r"^[A-Z][a-z]{2}, \d{2} [A-Z][a-z]{2} \d{4} \d{2}:\d{2}:\d{2} -0000$").unwrap();
        assert!(re.is_match(&now), "{now}");
    }
}
