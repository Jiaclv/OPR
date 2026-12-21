//! Port of `odoo/tools/json.py` (unit: tools-b).
//!
//! JSON used as JS in HTML (script tags) is problematic: `<script>` tags are
//! a special context which only waits for `</script>`. The `scriptsafe`
//! wrapper serialises like Python's `json.dumps` (same separators and
//! `ensure_ascii=True`) and its [`ScriptSafe::html`] escapes the HTML-unsafe
//! characters at the JSON level (`<` -> `\u003c`), which removes the XSS
//! issue without breaking the JSON.
//!
//! `json_default` and `stringify_keys` ported too; they take `Value`s (the
//! Rust stand-in for Python values).

use std::fmt;
use std::io;

use once_cell::sync::Lazy;
use regex::Regex;
use serde::Serialize;
use serde_json::ser::Formatter;

use odoo::prelude::*;

/// Replacement table for the HTML-unsafe characters
/// (`JSON_SCRIPTSAFE_MAPPER`). Returns the `\uXXXX` escape for the char.
pub fn json_scriptsafe_mapper(c: char) -> &'static str {
    match c {
        '&' => r"\u0026",
        '<' => r"\u003c",
        '>' => r"\u003e",
        '\u{2028}' => r"\u2028",
        '\u{2029}' => r"\u2029",
        _ => unreachable!("json_scriptsafe_mapper called with {c:?}"),
    }
}

/// The characters replaced by [`ScriptSafe::html`] (`r'[<>&\u2028\u2029]'`).
static SCRIPTSAFE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new("[<>&\u{2028}\u{2029}]").unwrap());

/// The `str` subclass `_ScriptSafe`: the serialised JSON, with an `__html__`
/// that escapes the HTML-unsafe characters straight in the serialised JSON
/// (that is safe because those characters are not JSON metacharacters and can
/// thus only occur inside strings). The `markupsafe.Markup` wrapper has no
/// Rust equivalent; `html()` returns the escaped text.
#[derive(Debug, Clone, PartialEq)]
pub struct ScriptSafe(String);

impl ScriptSafe {
    /// `__html__`: the JSON with `<`, `>`, `&`, U+2028 and U+2029 replaced by
    /// their `\uXXXX` escapes.
    pub fn html(&self) -> String {
        SCRIPTSAFE_RE
            .replace_all(&self.0, |caps: &regex::Captures| {
                json_scriptsafe_mapper(caps[0].chars().next().unwrap())
            })
            .into_owned()
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ScriptSafe {
    /// `str(script_safe)`: the serialised JSON as-is.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The `JSON` class of `odoo.tools.json` (`scriptsafe = JSON()` is the
/// instance used all over the code).
#[derive(Debug, Clone, Copy, Default)]
pub struct Json;

impl Json {
    /// `json.loads`.
    pub fn loads(&self, s: &str) -> OdooResult<Value> {
        serde_json::from_str::<serde_json::Value>(s)
            .map(Value::from_json)
            .map_err(|e| OdooError::internal(format!("{e}")))
    }

    /// `json.dumps` (with Python's default separators and `ensure_ascii=True`),
    /// wrapped in a [`ScriptSafe`].
    ///
    /// JSON used as JS in HTML (script tags) is problematic: standard HTML
    /// escaping does not work there (it breaks double quotes, and e.g. `<`
    /// would become `&lt;` in the resulting JSON/JS). Failing to escape
    /// embedded JSON means the JSON strings could contain `</script>` and
    /// thus become an XSS vector. The solution: use JSON-level unicode
    /// escapes for HTML-unsafe characters, done by [`ScriptSafe::html`].
    /// U+2028 and U+2029 are handled the same way as they are interpreted as
    /// newlines in JavaScript but not in JSON.
    ///
    /// # Warning
    ///
    /// except inside `<script>` elements, this should be escaped following the
    /// normal rules of the containing format.
    pub fn dumps(&self, obj: &Value) -> ScriptSafe {
        let mut buf = Vec::new();
        let mut serializer = serde_json::Serializer::with_formatter(&mut buf, PyJsonFormatter);
        // serialising a Value cannot fail (no user error); to_json() converts
        // dates/binary to their string forms like json_default does in Python
        obj.to_json()
            .serialize(&mut serializer)
            .unwrap_or_else(|e| unreachable!("in-memory JSON serialization failed: {e}"));
        ScriptSafe(String::from_utf8(buf).unwrap_or_default())
    }
}

/// `scriptsafe = JSON()`.
#[allow(non_upper_case_globals)]
pub static scriptsafe: Json = Json;

/// A `serde_json` formatter matching Python's `json.dumps` defaults:
/// separators `(', ', ': ')` and `ensure_ascii=True` (non-ASCII characters are
/// `\uXXXX`-escaped, with surrogate pairs outside the BMP).
struct PyJsonFormatter;

impl Formatter for PyJsonFormatter {
    fn begin_array_value<W>(&mut self, writer: &mut W, first: bool) -> io::Result<()>
    where
        W: ?Sized + io::Write,
    {
        if !first {
            writer.write_all(b", ")?;
        }
        Ok(())
    }

    fn begin_object_key<W>(&mut self, writer: &mut W, first: bool) -> io::Result<()>
    where
        W: ?Sized + io::Write,
    {
        if !first {
            writer.write_all(b", ")?;
        }
        Ok(())
    }

    fn begin_object_value<W>(&mut self, writer: &mut W) -> io::Result<()>
    where
        W: ?Sized + io::Write,
    {
        writer.write_all(b": ")
    }

    fn write_string_fragment<W>(&mut self, writer: &mut W, fragment: &str) -> io::Result<()>
    where
        W: ?Sized + io::Write,
    {
        // ensure_ascii=True
        for c in fragment.chars() {
            if c.is_ascii() {
                writer.write_all(&[c as u8])?;
            } else {
                write_unicode_escape(writer, c)?;
            }
        }
        Ok(())
    }

    // write_char_escape is not overridden: Python escapes \b \t \n \f \r \"
    // \\ and the other control characters as \uXXXX, and the serde_json
    // defaults do exactly that.
}

/// `\uXXXX` escape, surrogate pairs outside the BMP, like Python's
/// `json.dumps(ensure_ascii=True)`.
fn write_unicode_escape<W: ?Sized + io::Write>(writer: &mut W, c: char) -> io::Result<()> {
    let cp = c as u32;
    if cp < 0x10000 {
        write!(writer, "\\u{cp:04x}")
    } else {
        let v = cp - 0x10000;
        let hi = 0xD800 + (v >> 10);
        let lo = 0xDC00 + (v & 0x3FF);
        write!(writer, "\\u{hi:04x}\\u{lo:04x}")
    }
}

/// The `default=` function of `json.dumps` (`json_default`), for callers that
/// need to normalise a `Value` the way `json.dumps` would with it.
///
/// The Python version also handles `odoo.tools.func.lazy` values (returns
/// `obj._value`), `fields.Domain` (returns `list(obj)`) and any object with an
/// `as_dict` method; those types live in other units.
pub fn json_default(obj: &Value) -> OdooResult<Value> {
    match obj {
        // fields.Datetime.to_string(obj)
        Value::Datetime(dt) => Ok(Value::from(dt.format("%Y-%m-%d %H:%M:%S").to_string())),
        // fields.Date.to_string(obj)
        Value::Date(d) => Ok(Value::from(d.to_string())),
        // bytes: obj.decode() (strict UTF-8)
        Value::Binary(b) => Ok(Value::from(String::from_utf8(
            b.clone(),
        )
        .map_err(|e| OdooError::internal(format!("'utf-8' codec can't decode bytes: {e}")))?)),
        // Mapping: dict(obj)
        Value::Object(o) => Ok(Value::Object(o.clone())),
        // tuple: serialised like a list by json.dumps, nothing to do
        Value::Tuple(items) => Ok(Value::Array(items.clone())),
        // str(obj) — the Python fallback for anything else. The other Python
        // branches (lazy values, fields.Domain, as_dict() objects) cannot
        // occur here: a Value never holds those (see the status file).
        _ => Ok(Value::from(obj.to_string())),
    }
}

/// Recursively convert mapping keys to strings (`stringify_keys`).
///
/// Webhook sample payloads may contain mappings with non-string keys. In Rust
/// a `Value::Object` key is always a `String` (Python `str(k)` is then the
/// identity), so this is a deep copy of the object; non-mapping values are
/// returned unchanged. Only mappings are recursed into, like in Python.
pub fn stringify_keys(obj: Value) -> Value {
    match obj {
        Value::Object(o) => Value::Object(
            o.into_iter()
                .map(|(k, v)| (k, stringify_keys(v)))
                .collect(),
        ),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dumps_separators() {
        // Python: json.dumps({"a": 1, "b": [1, 2]}) == '{"a": 1, "b": [1, 2]}'
        let obj = v!({"a": 1, "b": v!([1, 2])});
        assert_eq!(scriptsafe.dumps(&obj).to_string(), r#"{"a": 1, "b": [1, 2]}"#);
    }

    #[test]
    fn test_dumps_keeps_script_tag_raw() {
        // dumps itself does not escape; html() does
        let obj = v!({"a": "</script>"});
        assert_eq!(scriptsafe.dumps(&obj).to_string(), r#"{"a": "</script>"}"#);
    }

    #[test]
    fn test_html_escapes() {
        // Python's re.sub replaces < and > alike
        let obj = v!({"a": "</script>"});
        assert_eq!(scriptsafe.dumps(&obj).html(), r#"{"a": "\u003c/script\u003e"}"#);
        let obj = v!({"a": "x < y & z > w"});
        assert_eq!(scriptsafe.dumps(&obj).html(), r#"{"a": "x \u003c y \u0026 z \u003e w"}"#);
    }

    #[test]
    fn test_html_escapes_line_separators() {
        let obj = v!({"a": "a\u{2028}b\u{2029}c"});
        assert_eq!(scriptsafe.dumps(&obj).html(), r#"{"a": "a\u2028b\u2029c"}"#);
    }

    #[test]
    fn test_dumps_ensure_ascii() {
        assert_eq!(scriptsafe.dumps(&Value::from("caf\u{e9}")).to_string(), r#""caf\u00e9""#);
        // astral plane: surrogate pair
        assert_eq!(scriptsafe.dumps(&Value::from("\u{1f600}")).to_string(), r#""\ud83d\ude00""#);
    }

    #[test]
    fn test_html_roundtrip_through_loads() {
        // the escaped JSON parses back to the same value
        let obj = v!({"a": "</script>&"});
        let escaped = scriptsafe.dumps(&obj).html();
        assert_eq!(scriptsafe.loads(&escaped).unwrap(), obj);
    }

    #[test]
    fn test_loads() {
        assert_eq!(scriptsafe.loads(r#"{"a": 1}"#).unwrap(), v!({"a": 1}));
        assert_eq!(scriptsafe.loads("[1, 2]").unwrap(), v!([1, 2]));
        assert!(scriptsafe.loads("{invalid").is_err());
    }

    #[test]
    fn test_json_default() {
        use chrono::NaiveDate;
        let d = NaiveDate::from_ymd_opt(2024, 1, 5).unwrap();
        assert_eq!(
            json_default(&Value::Date(d)).unwrap(),
            Value::from("2024-01-05")
        );
        let dt = NaiveDate::from_ymd_opt(2024, 1, 5)
            .unwrap()
            .and_hms_opt(6, 7, 8)
            .unwrap();
        assert_eq!(
            json_default(&Value::Datetime(dt)).unwrap(),
            Value::from("2024-01-05 06:07:08")
        );
        assert_eq!(json_default(&Value::Binary(b"hi".to_vec())).unwrap(), Value::from("hi"));
        assert_eq!(json_default(&Value::from("x")).unwrap(), Value::from("x"));
    }

    #[test]
    fn test_stringify_keys() {
        // keys are always strings on a Value; nested objects are copied
        let obj = v!({"a": v!({"b": v!([1, 2])}), "c": null});
        assert_eq!(stringify_keys(obj.clone()), obj);
        let plain = Value::from(3);
        assert_eq!(stringify_keys(plain.clone()), plain);
    }
}
