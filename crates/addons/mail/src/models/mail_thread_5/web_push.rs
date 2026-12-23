//! The web-push payload helpers of `mail.thread` (`mail_thread.py:4805-4876`):
//! the payload truncation (`_web_push_truncate_payload`) and the payload size
//! limit (`_truncate_payload_get_max_payload_length`), with the
//! `mail.tools.web_push` constants they derive from.
//!
//! Python's `json.dumps` / `json.loads` are the ones of the standard library:
//! the dumps run through `odoo_tools::json::scriptsafe` (the Python-shaped,
//! `ensure_ascii` serializer), and the decode of the truncated body is
//! reimplemented in [`py_json_decode_string_body`] with CPython's scanner
//! error positions (`json.decoder.JSONDecodeError.pos`), which the fallback
//! branch of the truncation reads.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

/// `MAX_PAYLOAD_SIZE` (mail/tools/web_push.py): the maximum encrypted payload
/// size we may send to web push servers.
pub(super) const MAX_PAYLOAD_SIZE: i64 = 4096;
/// `ENCRYPTION_HEADER_SIZE`: the header required by the AES128GCM encryption.
pub(super) const ENCRYPTION_HEADER_SIZE: i64 = 16 + 4 + 1 + (1 + 32 + 32);
/// `ENCRYPTION_BLOCK_OVERHEAD`: the overhead of encrypting one block (the
/// payload never exceeds one block).
pub(super) const ENCRYPTION_BLOCK_OVERHEAD: i64 = 1 + 16;

method! {
    /// `_web_push_truncate_payload(self, payload)` (mail_thread.py:4805),
    /// `@api.model`: check the payload limit of ~3990 bytes to avoid 413 error
    /// return codes (see `_truncate_payload_get_max_payload_length` for the
    /// exact limit).
    ///
    /// When sending a push notification, the entire encrypted json payload
    /// should be no more than 4096 bytes in length. To ensure this, when
    /// possible, the body contents of the notification are truncated in such a
    /// way that the end result will not exceed that limit.
    ///
    /// Example Truncation:
    ///     We know there is an encryption overhead of 10 bytes, and a total
    ///     limit of 50 bytes. The payload is
    ///     `{"messageId": "5291", "body": "A very long text"}`. So we have an
    ///     effective payload length of (50 - 10) = 40. Our full payload is 49
    ///     bytes, of which 16 bytes are text we are willing to truncate. We
    ///     must remove 9 bytes, such that the payload becomes effectively
    ///     `{"messageId": "5291", "body": "A very "}`.
    ///
    /// :param dict payload: Current payload to truncate.
    /// :return: The truncated payload;
    ///
    /// Deviation from the Python: dicts cannot be mutated in place through a
    /// dynamic call, so the port returns the updated payload and the callers
    /// store it back (like `_track_add_data_values`).
    pub async fn _web_push_truncate_payload(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let payload: Object = Object::from_value(&p.get("payload", Value::Null)?)?;
        p.done()?;
        let _ = recs;
        let truncated = truncate_payload(&payload, truncate_payload_get_max_payload_length())?;
        Ok(Ret::Value(Value::Object(truncated)))
    }
}

method! {
    /// `_truncate_payload_get_max_payload_length(self)` (mail_thread.py:4862),
    /// `@staticmethod`: define the maximum length we want for the payload.
    ///
    /// This limit is derived from: the maximum encrypted payload size we may
    /// send to web push servers, the header required using AES128GCM
    /// encryption, and the overhead of encrypting one block. Payload will not
    /// exceed 1 block as the point here is to keep everything within the
    /// default (and max) block size.
    pub async fn _truncate_payload_get_max_payload_length(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::Value(v!(truncate_payload_get_max_payload_length())))
    }
}

/// `self._truncate_payload_get_max_payload_length()`: the static computation
/// behind the registered method.
pub(super) fn truncate_payload_get_max_payload_length() -> i64 {
    MAX_PAYLOAD_SIZE - ENCRYPTION_HEADER_SIZE - ENCRYPTION_BLOCK_OVERHEAD
}

/// The body of `_web_push_truncate_payload`, factored out for tests with a
/// limit other than the real one (the docstring example uses 50 bytes). The
/// Python method mutates `payload` and returns it; the port returns the
/// updated dict.
fn truncate_payload(payload: &Object, max_length: i64) -> OdooResult<Object> {
    // json.dumps(payload).encode(): the Python serializer is ensure_ascii by
    // default, so the length is the length of the escaped ASCII form
    let payload_length = odoo_tools::json::scriptsafe.dumps(&Value::Object(payload.clone())).to_string().len();
    // Python: `payload['options']['body']` — a KeyError when missing
    let body_value = payload
        .get("options")
        .and_then(|options| options.get("body"))
        .cloned()
        .ok_or_else(|| OdooError::internal("KeyError: 'options.body' in the web push payload"))?;
    // Python: `json.dumps(payload['options']['body'])[1:-1]` — the escaped
    // JSON string form without the quotes (pure ASCII, like every
    // ensure_ascii dump)
    let body_json = odoo_tools::json::scriptsafe.dumps(&body_value).to_string();
    let body = &body_json[1..body_json.len() - 1];
    let body_length = body.len();

    let mut payload = payload.clone();
    if payload_length as i64 > max_length {
        let body_max_length = 0i64.max(max_length - payload_length as i64 + body_length as i64) as usize;
        // truncate to max length and try to loads again; if there's any
        // error, it will be a unicode error, the error position gives us the
        // start of the codepoint — remove everything after that + the
        // preceding escape marker (\u)
        let truncated_body = match py_json_decode_string_body(&body[..body_max_length].trim_end_matches('\\')) {
            Ok(decoded) => decoded,
            Err(error) => py_json_decode_string_body(&body[..error.pos - 2]).map_err(|retry| {
                OdooError::internal(format!("the truncated web push body does not decode: {retry}"))
            })?,
        };
        if let Some(Value::Object(options)) = payload.get_mut("options") {
            options.insert("body".to_string(), Value::from(truncated_body));
        }
    }
    Ok(payload)
}

/// `json.loads(f'"{body}"')` for the truncated body: decode the body of a
/// JSON string literal (the text between the quotes). The Python error branch
/// reads `json_error.pos`, the 0-based position in the quoted string where
/// the scanner failed, so [`JsonStringError`] carries the same positions:
///
/// * a truncated `\uXXXX` escape fails at the position of the `u`
///   (backslash position + 2), like CPython's `Invalid \uXXXX escape`;
/// * an unknown escape letter fails at the position of the backslash
///   (+ 1), like CPython's `Invalid \escape`;
/// * a string ending on a lone backslash fails at 0, like CPython's
///   `Unterminated string starting at` (unreachable: the caller strips the
///   trailing backslashes first);
/// * a lone UTF-16 surrogate fails like a truncated `\uXXXX` — Python accepts
///   it, but a Rust string cannot hold one (a documented deviation: the
///   fallback drops the incomplete surrogate escape).
///
/// The input is the `ensure_ascii` output of `json.dumps`, so it only holds
/// printable ASCII and `\uXXXX` escapes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct JsonStringError {
    /// The `JSONDecodeError.pos` stand-in: the failure position in the quoted
    /// string (`"` + body + `"`).
    pub pos: usize,
    /// The Python error message.
    pub message: &'static str,
}

impl std::fmt::Display for JsonStringError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} (pos {})", self.message, self.pos)
    }
}

pub(crate) fn py_json_decode_string_body(body: &str) -> Result<String, JsonStringError> {
    let mut out = String::with_capacity(body.len());
    let bytes = body.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte != b'\\' {
            out.push_str(&body[index..index + 1]);
            index += 1;
            continue;
        }
        // an escape sequence: the scanner position is index + 1 in the body,
        // + 2 once the opening quote of the Python f-string is counted
        let Some(&next) = bytes.get(index + 1) else {
            // "Unterminated string starting at" — the Python error points at
            // the opening quote of the string
            return Err(JsonStringError { pos: 0, message: "Unterminated string starting at" });
        };
        match next {
            b'"' => {
                out.push('"');
                index += 2;
            }
            b'\\' => {
                out.push('\\');
                index += 2;
            }
            b'/' => {
                out.push('/');
                index += 2;
            }
            b'b' => {
                out.push('\u{8}');
                index += 2;
            }
            b'f' => {
                out.push('\u{c}');
                index += 2;
            }
            b'n' => {
                out.push('\n');
                index += 2;
            }
            b'r' => {
                out.push('\r');
                index += 2;
            }
            b't' => {
                out.push('\t');
                index += 2;
            }
            b'u' => {
                let (ch, consumed) = unicode_escape(bytes, index).ok_or(JsonStringError {
                    // the Python error position is the one of the `u`
                    pos: index + 2,
                    message: "Invalid \\uXXXX escape",
                })?;
                out.push(ch);
                index += consumed;
            }
            _ => {
                // "Invalid \escape" — the Python error position is the one of
                // the backslash
                return Err(JsonStringError { pos: index + 1, message: "Invalid \\escape" });
            }
        }
    }
    Ok(out)
}

/// Decode one `\uXXXX` escape at ``index`` (the position of the backslash),
/// joining surrogate pairs. Returns the decoded char and the number of body
/// bytes consumed; a truncated escape or a lone surrogate gives `None`.
fn unicode_escape(bytes: &[u8], index: usize) -> Option<(char, usize)> {
    let first = hex_code_point(bytes, index + 2)?;
    match first {
        0xD800..=0xDBFF => {
            // a high surrogate: only complete when `\uXXXX` follows with the
            // low half
            if bytes.get(index + 6) != Some(&b'\\') || bytes.get(index + 7) != Some(&b'u') {
                return None;
            }
            let second = hex_code_point(bytes, index + 8)?;
            if !(0xDC00..=0xDFFF).contains(&second) {
                return None;
            }
            let scalar = 0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00);
            Some((char::from_u32(scalar)?, 12))
        }
        0xDC00..=0xDFFF => None,
        _ => Some((char::from_u32(first)?, 6)),
    }
}

/// The 4 hex digits of a `\uXXXX` escape at ``index`` (the position of the
/// first digit), or `None` when fewer than 4 remain or one is not hex.
fn hex_code_point(bytes: &[u8], index: usize) -> Option<u32> {
    if index + 4 > bytes.len() {
        return None;
    }
    let mut value = 0u32;
    for byte in &bytes[index..index + 4] {
        let digit = match byte {
            b'0'..=b'9' => (byte - b'0') as u32,
            b'a'..=b'f' => (byte - b'a' + 10) as u32,
            b'A'..=b'F' => (byte - b'A' + 10) as u32,
            _ => return None,
        };
        value = value * 16 + digit;
    }
    Some(value)
}

// ---------------------------------------------------------------------------
// Tests (the expectations were computed with CPython; see the status file)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// `json.loads('"' + body + '"')` through the port, with the Python
    /// fallback cut applied on failure: what `_web_push_truncate_payload`
    /// actually does with the error position.
    fn loads_with_fallback(body: &str) -> String {
        match py_json_decode_string_body(body) {
            Ok(decoded) => decoded,
            Err(error) => py_json_decode_string_body(&body[..error.pos - 2])
                .unwrap_or_else(|error| panic!("the fallback decode fails: {error}")),
        }
    }

    #[test]
    fn test_max_payload_length_matches_the_constants() {
        // MAX_PAYLOAD_SIZE - ENCRYPTION_HEADER_SIZE - ENCRYPTION_BLOCK_OVERHEAD
        assert_eq!(truncate_payload_get_max_payload_length(), 4096 - 86 - 17);
        assert_eq!(truncate_payload_get_max_payload_length(), 3993);
    }

    #[test]
    fn test_decode_string_body_matches_python() {
        // the successful decodes
        assert_eq!(py_json_decode_string_body(""), Ok(String::new()));
        assert_eq!(py_json_decode_string_body("a b"), Ok("a b".to_string()));
        assert_eq!(py_json_decode_string_body(r"a\tb"), Ok("a\tb".to_string()));
        assert_eq!(
            py_json_decode_string_body(r"ab\nc\u00e9"),
            Ok("ab\nc\u{e9}".to_string())
        );
        assert_eq!(
            py_json_decode_string_body(r"B\ud83d\ude00"),
            Ok("B\u{1f600}".to_string()),
            "a complete surrogate pair joins"
        );
    }

    #[test]
    fn test_decode_string_body_error_positions_match_python() {
        // CPython: json.loads('"B\\u00d"') -> Invalid \uXXXX escape, pos 3
        let error = py_json_decode_string_body(r"B\u00d").unwrap_err();
        assert_eq!(error.pos, 3);
        assert_eq!(error.message, "Invalid \\uXXXX escape");
        // the fallback cut of the Python branch gives "B" (the docstring
        // example: truncating "BØDY" of 3 bytes must give "B")
        assert_eq!(loads_with_fallback(r"B\u00d"), "B");
        // shorter \u escapes fail at the same position
        assert_eq!(py_json_decode_string_body(r"B\u0").unwrap_err().pos, 3);
        assert_eq!(py_json_decode_string_body(r"B\u").unwrap_err().pos, 3);
        // CPython: json.loads('"B\\x4"') -> Invalid \escape, pos 2; the
        // fallback cut gives ''
        let error = py_json_decode_string_body(r"B\x4").unwrap_err();
        assert_eq!(error.pos, 2);
        assert_eq!(error.message, "Invalid \\escape");
        assert_eq!(loads_with_fallback(r"B\x4"), "");
        // CPython: json.loads('"ab\\nc\\u00e9\\u0"') -> pos 13, cut "ab\\nc\\u00e9"
        let error = py_json_decode_string_body(r"ab\nc\u00e9\u0").unwrap_err();
        assert_eq!(error.pos, 13);
        assert_eq!(loads_with_fallback(r"ab\nc\u00e9\u0"), "ab\nc\u{e9}");
    }

    #[test]
    fn test_decode_string_body_rejects_lone_surrogates() {
        // Python decodes a lone surrogate; a Rust string cannot hold one, so
        // the port fails like a truncated \uXXXX and the fallback drops the
        // escape (documented deviation)
        let error = py_json_decode_string_body(r"B\ud83d").unwrap_err();
        assert_eq!(error.pos, 3);
        assert_eq!(loads_with_fallback(r"B\ud83d"), "B");
        // a high surrogate followed by a non-low one is not a pair either
        assert!(py_json_decode_string_body(r"\ud83d\u00e9").is_err());
    }

    #[test]
    fn test_truncate_payload_matches_the_docstring_example() {
        // the docstring example ("A very long text" -> "A very "), on the real
        // payload shape (`payload['options']['body']`) with the example numbers
        // (50 bytes of budget, 10 bytes of encryption overhead): the truncated
        // body of 7 bytes keeps the payload at 40 bytes
        let payload = vals! {"messageId": "5291", "options": vals! {"body": "A very long text"}};
        let truncated = truncate_payload(&payload, 53).unwrap();
        assert_eq!(
            odoo_tools::json::scriptsafe.dumps(&Value::Object(truncated)).to_string(),
            r#"{"messageId": "5291", "options": {"body": "A very "}}"#,
        );
    }

    #[test]
    fn test_truncate_payload_cuts_the_unicode_body_cleanly() {
        // the second example of the docstring: {"body": "BØDY"} truncated of
        // 3 bytes becomes {"body": "B"} (the \u00d8 escape is incomplete at
        // the cut, the fallback removes it whole)
        let payload = vals! {"options": vals! {"body": "B\u{d8}DY"}};
        let dumps = odoo_tools::json::scriptsafe.dumps(&Value::Object(payload.clone())).to_string();
        assert_eq!(dumps, r#"{"options": {"body": "B\u00d8DY"}}"#);
        let truncated = truncate_payload(&payload, dumps.len() as i64 - 3).unwrap();
        assert_eq!(
            odoo_tools::json::scriptsafe.dumps(&Value::Object(truncated)).to_string(),
            r#"{"options": {"body": "B"}}"#,
        );
    }

    #[test]
    fn test_truncate_payload_keeps_short_payloads() {
        let payload = vals! {"options": vals! {"body": "Hello"}};
        let truncated = truncate_payload(&payload, 3993).unwrap();
        assert_eq!(truncated, payload, "nothing to truncate below the limit");
    }
}
