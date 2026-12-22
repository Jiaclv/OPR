//! Port of `odoo/sql_db.py`: the PostgreSQL connector.
//!
//! Like psycopg2, queries keep their `%s` / `%(name)s` placeholders: parameters
//! are rendered client-side ([`mogrify`]) and the statement goes through the
//! simple query protocol. The SQL strings of the Python source therefore work as
//! they are, including `IN %s` with a tuple ([`Value::Tuple`]) and `ARRAY[...]`
//! for lists ([`Value::Array`]). Results come back as [`Value`], decoded by
//! column type, with `numeric` converted to `float` like Odoo registers it.
//!
//! A [`Cursor`] is one transaction (REPEATABLE READ) on a pooled connection. It
//! is cheap to clone and every method takes `&self`, so hooks and environments
//! can hold their own handle to the same transaction.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, OnceLock, RwLock};
use std::time::Instant;

use chrono::{NaiveDate, NaiveDateTime, TimeDelta as ChronoDelta};
use either::Either;
use futures::StreamExt;
use sqlx::postgres::{PgConnectOptions, PgConnection, PgDatabaseError, PgPoolOptions, PgSslMode, PgValueRef};
use sqlx::pool::PoolConnection;
use sqlx::{Column as _, Pool, Postgres, Row as _};
use tokio::sync::Mutex;

use crate::config;
use crate::exceptions::{OdooError, OdooResult, SqlError};
use crate::value::{parse_datetime, Object, TimeDelta, Value};

/// Decent limit on the size of IN queries (`odoo.tools.constants.IN_MAX`).
pub const IN_MAX: usize = 65535;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

static SQL_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Number of queries executed since the process started (`sql_db.sql_counter`).
pub fn sql_counter() -> u64 {
    SQL_COUNTER.load(Ordering::Relaxed)
}

// ---------------------------------------------------------------------------
// Parameters: rendering Python-style values as SQL literals
// ---------------------------------------------------------------------------

fn quote_str(s: &str) -> String {
    // standard_conforming_strings is on: a backslash is an ordinary character,
    // only the quote has to be doubled (this is what psycopg2 does).
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for c in s.chars() {
        if c == '\'' {
            out.push_str("''");
        } else {
            out.push(c);
        }
    }
    out.push('\'');
    out
}

fn float_literal(x: f64) -> String {
    // Rust's Debug formatting is the shortest round-trip repr, like Python's.
    if x.is_nan() {
        "'NaN'::float8".to_string()
    } else if x.is_infinite() {
        if x > 0.0 { "'Infinity'::float8".to_string() } else { "'-Infinity'::float8".to_string() }
    } else {
        format!("{x:?}")
    }
}

/// Render a value as a SQL literal, the way psycopg2 adapts Python values:
/// `None` → `NULL`, `str` → `'...'`, `bytes` → `'\x..'::bytea`,
/// `date`/`datetime` → quoted with a cast, `timedelta` → `'..'::interval`,
/// `list` → `ARRAY[..]`, `tuple` → `(..)`, `dict` → its JSON as a string.
pub fn render_literal(v: &Value) -> String {
    match v {
        Value::Null => "NULL".to_string(),
        Value::Bool(b) => if *b { "true" } else { "false" }.to_string(),
        Value::Int(i) => i.to_string(),
        Value::Float(x) => float_literal(*x),
        Value::Str(s) => quote_str(s),
        Value::Binary(b) => {
            let mut hexs = String::with_capacity(b.len() * 2);
            for byte in b {
                let _ = write!(hexs, "{byte:02x}");
            }
            format!("'\\x{hexs}'::bytea")
        }
        Value::Date(d) => format!("'{}'::date", d.format("%Y-%m-%d")),
        Value::Datetime(dt) => format!("'{}'::timestamp", dt.format("%Y-%m-%d %H:%M:%S%.f")),
        Value::Timedelta(t) => format!("'{}'::interval", format!("{:.6}", t.total_seconds())),
        Value::Array(items) if items.is_empty() => "'{}'".to_string(),
        Value::Array(items) => {
            let inner: Vec<String> = items.iter().map(render_literal).collect();
            format!("ARRAY[{}]", inner.join(", "))
        }
        Value::Tuple(items) if items.is_empty() => "(NULL)".to_string(),
        Value::Tuple(items) => {
            let inner: Vec<String> = items.iter().map(render_literal).collect();
            format!("({})", inner.join(", "))
        }
        Value::Object(_) => quote_str(&v.to_json().to_string()),
    }
}

fn utf8_len(first: u8) -> usize {
    match first {
        0x00..=0x7f => 1,
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        _ => 4,
    }
}

fn is_ident_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c >= 0x80
}

/// Copy a quoted section starting at the opening quote at `i`; returns the index
/// just after the closing quote (or the end of the input).
fn copy_quoted(s: &str, b: &[u8], mut i: usize, quote: u8, backslash_escapes: bool, out: &mut String) -> usize {
    let n = b.len();
    out.push(quote as char);
    i += 1;
    while i < n {
        let c = b[i];
        if c == quote {
            if i + 1 < n && b[i + 1] == quote {
                out.push_str(&s[i..i + 2]);
                i += 2;
                continue;
            }
            out.push(quote as char);
            return i + 1;
        }
        if backslash_escapes && c == b'\\' && i + 1 < n {
            out.push_str(&s[i..i + 1 + utf8_len(b[i + 1])]);
            i += 1 + utf8_len(b[i + 1]);
            continue;
        }
        let l = utf8_len(c);
        out.push_str(&s[i..i + l]);
        i += l;
    }
    n
}

/// Replace `%s` / `%(name)s` placeholders with literals; `next` yields the value
/// for each placeholder. Literal strings, quoted identifiers, comments and
/// `$$dollar$$` strings are copied through untouched.
fn interpolate<N: FnMut(Option<&str>) -> OdooResult<Value>>(
    query: &str,
    next: &mut N,
) -> OdooResult<String> {
    let b = query.as_bytes();
    let n = b.len();
    let mut out = String::with_capacity(n + 16);
    let mut i = 0;
    while i < n {
        let c = b[i];
        match c {
            b'\'' => i = copy_quoted(query, b, i, b'\'', false, &mut out),
            b'"' => i = copy_quoted(query, b, i, b'"', false, &mut out),
            b'-' if i + 1 < n && b[i + 1] == b'-' => {
                while i < n && b[i] != b'\n' {
                    let l = utf8_len(b[i]);
                    out.push_str(&query[i..i + l]);
                    i += l;
                }
            }
            b'/' if i + 1 < n && b[i + 1] == b'*' => {
                let mut depth = 0usize;
                while i < n {
                    if i + 1 < n && b[i] == b'/' && b[i + 1] == b'*' {
                        depth += 1;
                        out.push_str("/*");
                        i += 2;
                    } else if i + 1 < n && b[i] == b'*' && b[i + 1] == b'/' {
                        depth -= 1;
                        out.push_str("*/");
                        i += 2;
                        if depth == 0 {
                            break;
                        }
                    } else {
                        let l = utf8_len(b[i]);
                        out.push_str(&query[i..i + l]);
                        i += l;
                    }
                }
            }
            // E'...' escape string: backslashes are escapes inside.
            b'e' | b'E' if i + 1 < n && b[i + 1] == b'\'' && (i == 0 || !is_ident_char(b[i - 1])) => {
                out.push(c as char);
                i = copy_quoted(query, b, i + 1, b'\'', true, &mut out);
            }
            b'$' => {
                // $tag$ ... $tag$
                let mut j = i + 1;
                while j < n && (b[j].is_ascii_alphanumeric() || b[j] == b'_') {
                    j += 1;
                }
                let opens_tag = j < n && b[j] == b'$' && !(j == i + 2 && b[i + 1].is_ascii_digit());
                if opens_tag {
                    let tag = &query[i..=j];
                    let body_start = j + 1;
                    match query[body_start..].find(tag) {
                        Some(pos) => {
                            let end = body_start + pos + tag.len();
                            out.push_str(&query[i..end]);
                            i = end;
                        }
                        None => {
                            out.push_str(&query[i..]);
                            i = n;
                        }
                    }
                } else {
                    out.push('$');
                    i += 1;
                }
            }
            b'%' if i + 1 < n && b[i + 1] == b'%' => {
                out.push('%');
                i += 2;
            }
            b'%' if i + 1 < n && b[i + 1] == b's' => {
                let v = next(None)?;
                out.push_str(&render_literal(&v));
                i += 2;
            }
            b'%' if i + 1 < n && b[i + 1] == b'(' => {
                let start = i + 2;
                let rel = query[start..].find(")s").ok_or_else(|| {
                    OdooError::internal(format!("unterminated named placeholder in query: {query}"))
                })?;
                let v = next(Some(&query[start..start + rel]))?;
                out.push_str(&render_literal(&v));
                i = start + rel + 2;
            }
            b'%' => {
                return Err(OdooError::internal(format!("unsupported format character in query: {query}")));
            }
            _ => {
                let l = utf8_len(c);
                out.push_str(&query[i..i + l]);
                i += l;
            }
        }
    }
    Ok(out)
}

/// `cr.mogrify(query, params)`: the SQL text with positional parameters inlined.
pub fn mogrify(query: &str, params: &[Value]) -> OdooResult<String> {
    let mut idx = 0usize;
    interpolate(query, &mut |name| match name {
        None => match params.get(idx) {
            Some(v) => {
                idx += 1;
                Ok(v.clone())
            }
            None => Err(OdooError::internal(format!("not enough parameters for query: {query}"))),
        },
        Some(_) => Err(OdooError::internal(format!(
            "named placeholder used with positional parameters: {query}"
        ))),
    })
}

/// `cr.mogrify(query, params)` with a dict of parameters (`%(name)s`).
pub fn mogrify_named(query: &str, params: &Object) -> OdooResult<String> {
    interpolate(query, &mut |name| {
        let name = name.unwrap_or_default();
        params
            .get(name)
            .cloned()
            .ok_or_else(|| OdooError::internal(format!("missing parameter '{name}' for query: {query}")))
    })
}

/// Quote an identifier (`psycopg2.sql.Identifier(name).as_string(cr)`).
pub fn quote_identifier(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

// ---------------------------------------------------------------------------
// Results: decoding PostgreSQL text into Value
// ---------------------------------------------------------------------------

/// Split the text form of a PostgreSQL array into its top-level elements.
/// `None` is SQL NULL; nested arrays keep their braces.
pub fn parse_pg_array(text: &str) -> Option<Vec<Option<String>>> {
    parse_pg_array_items(text).map(|items| items.into_iter().map(|item| item.map(|(t, _)| t)).collect())
}

/// Like [`parse_pg_array``], also telling whether each element was quoted (a
/// quoted element is never a nested array).
fn parse_pg_array_items(text: &str) -> Option<Vec<Option<(String, bool)>>> {
    let b = text.as_bytes();
    let n = b.len();
    let mut i = 0;
    while i < n && b[i].is_ascii_whitespace() {
        i += 1;
    }
    if i >= n || b[i] != b'{' {
        return None;
    }
    i += 1;
    let mut items = Vec::new();
    loop {
        while i < n && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= n {
            return None;
        }
        let item: Option<(String, bool)> = match b[i] {
            b'}' => break,
            b'"' => {
                let mut s = String::new();
                i += 1;
                loop {
                    if i >= n {
                        return None;
                    }
                    match b[i] {
                        b'\\' if i + 1 < n => {
                            let l = utf8_len(b[i + 1]);
                            s.push_str(&text[i + 1..i + 1 + l]);
                            i += 1 + l;
                        }
                        b'"' if i + 1 < n && b[i + 1] == b'"' => {
                            s.push('"');
                            i += 2;
                        }
                        b'"' => {
                            i += 1;
                            break;
                        }
                        _ => {
                            let l = utf8_len(b[i]);
                            s.push_str(&text[i..i + l]);
                            i += l;
                        }
                    }
                }
                Some((s, true))
            }
            b'{' => {
                let start = i;
                let mut depth = 0usize;
                while i < n {
                    match b[i] {
                        b'"' => {
                            i += 1;
                            while i < n && b[i] != b'"' {
                                if b[i] == b'\\' {
                                    i += 1;
                                }
                                i += 1;
                            }
                            i += 1;
                        }
                        b'{' => {
                            depth += 1;
                            i += 1;
                        }
                        b'}' => {
                            depth -= 1;
                            i += 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => i += 1,
                    }
                }
                Some((text[start..i].to_string(), false))
            }
            _ => {
                let start = i;
                while i < n && b[i] != b',' && b[i] != b'}' {
                    i += 1;
                }
                let token = &text[start..i];
                if token.eq_ignore_ascii_case("NULL") {
                    None
                } else {
                    Some((token.to_string(), false))
                }
            }
        };
        items.push(item);
        while i < n && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < n && b[i] == b',' {
            i += 1;
            continue;
        }
        if i < n && b[i] == b'}' {
            break;
        }
        if i >= n {
            break;
        }
        return None;
    }
    Some(items)
}

fn parse_interval(text: &str) -> Option<TimeDelta> {
    const UNITS: &[(&str, f64)] = &[
        ("year", 365.0 * 86_400.0),
        ("years", 365.0 * 86_400.0),
        ("y", 365.0 * 86_400.0),
        ("mon", 30.0 * 86_400.0),
        ("mons", 30.0 * 86_400.0),
        ("month", 30.0 * 86_400.0),
        ("months", 30.0 * 86_400.0),
        ("week", 7.0 * 86_400.0),
        ("weeks", 7.0 * 86_400.0),
        ("day", 86_400.0),
        ("days", 86_400.0),
        ("hour", 3600.0),
        ("hours", 3600.0),
        ("minute", 60.0),
        ("minutes", 60.0),
        ("min", 60.0),
        ("sec", 1.0),
        ("secs", 1.0),
        ("second", 1.0),
        ("seconds", 1.0),
        ("s", 1.0),
    ];
    // psycopg2 converts months to 30 days and years to 365 days.
    let tokens: Vec<&str> = text.split_whitespace().collect();
    let mut micros: i64 = 0;
    let mut i = 0;
    while i < tokens.len() {
        let token = tokens[i];
        if i + 1 < tokens.len() {
            if let Ok(amount) = token.parse::<f64>() {
                if let Some((_, seconds)) = UNITS.iter().find(|(unit, _)| *unit == tokens[i + 1]) {
                    micros += (amount * seconds * 1_000_000.0) as i64;
                    i += 2;
                    continue;
                }
            }
        }
        // "[+-]HH:MM:SS[.f]", the clock part of PostgreSQL's interval output
        let (sign, clock) = match token.strip_prefix('-') {
            Some(c) => (-1i64, c),
            None => (1i64, token.strip_prefix('+').unwrap_or(token)),
        };
        let mut parts = clock.split(':');
        if let (Some(h), Some(m), Some(s)) = (parts.next(), parts.next(), parts.next()) {
            if let (Ok(h), Ok(m), Ok(s)) = (h.parse::<i64>(), m.parse::<i64>(), s.parse::<f64>()) {
                micros += sign * (h * 3600 + m * 60) * 1_000_000 + sign * (s * 1_000_000.0) as i64;
            }
        }
        i += 1;
    }
    Some(TimeDelta::from_micros(micros))
}

/// Decode one text value of the PostgreSQL type with this OID (`None` →
/// `Value::Null`). OIDs are the ones of PostgreSQL's `pg_type` catalog, which a
/// result set always carries — the same information psycopg2 decodes with.
pub fn decode_pg_value(oid: Option<u32>, text: Option<&str>) -> Value {
    let (Some(oid), Some(text)) = (oid, text) else {
        return Value::Null;
    };
    decode_oid(oid, text)
}

fn decode_oid(oid: u32, text: &str) -> Value {
    match oid {
        // bool
        16 => Value::Bool(text == "t" || text == "true"),
        // bytea
        17 => decode_bytea(text),
        // int8, int2, int4, oid, xid, cid, xid8
        20 | 21 | 23 | 26 | 28 | 29 | 5069 => text.parse::<i64>().map(Value::Int).unwrap_or(Value::from(text)),
        // float4, float8, numeric: Odoo registers numeric as float
        700 | 701 | 1700 => match text {
            "NaN" => Value::Float(f64::NAN),
            "Infinity" => Value::Float(f64::INFINITY),
            "-Infinity" => Value::Float(f64::NEG_INFINITY),
            _ => text.parse::<f64>().map(Value::Float).unwrap_or(Value::from(text)),
        },
        // date
        1082 => NaiveDate::parse_from_str(text.trim(), "%Y-%m-%d").map(Value::Date).unwrap_or(Value::from(text)),
        // timestamp
        1114 => parse_datetime(text.trim()).map(Value::Datetime).unwrap_or(Value::from(text)),
        // timestamptz
        1184 => decode_timestamptz(text.trim()).map(Value::Datetime).unwrap_or(Value::from(text)),
        // json, jsonb
        114 | 3802 => {
            serde_json::from_str::<serde_json::Value>(text).map(Value::from_json).unwrap_or(Value::from(text))
        }
        // interval
        1186 => parse_interval(text).map(Value::Timedelta).unwrap_or(Value::from(text)),
        _ => match array_element_oid(oid) {
            // arrays: decode every element with the element's type
            Some(element) => match parse_pg_array_items(text) {
                Some(items) => Value::Array(
                    items
                        .into_iter()
                        .map(|item| match item {
                            None => Value::Null,
                            // a second dimension of a multi-dimensional array
                            Some((t, false)) if t.starts_with('{') && array_element_oid(element).is_some() => {
                                decode_oid(oid, &t)
                            }
                            Some((t, _)) => decode_oid(element, &t),
                        })
                        .collect(),
                ),
                None => Value::from(text),
            },
            // text, varchar, bpchar, name, "char", uuid, inet, time, money, unknown, enums...
            None => Value::from(text),
        },
    }
}

fn decode_bytea(text: &str) -> Value {
    let digits = text.strip_prefix("\\x").or_else(|| text.strip_prefix("0x")).unwrap_or("");
    let bytes: Option<Vec<u8>> =
        (0..digits.len()).step_by(2).map(|k| u8::from_str_radix(&digits[k..k + 2], 16).ok()).collect();
    match bytes {
        Some(b) => Value::Binary(b),
        None => Value::from(text),
    }
}

/// The element type OID of a built-in array type.
fn array_element_oid(oid: u32) -> Option<u32> {
    Some(match oid {
        1000 => 16,   // _bool
        1001 => 17,   // _bytea
        1002 => 18,   // _char
        1003 => 19,   // _name
        1005 => 21,   // _int2
        1006 => 22,   // _int2vector
        1007 => 23,   // _int4
        1008 => 24,   // _regproc
        1009 => 25,   // _text
        1010 => 27,   // _tid
        1011 => 28,   // _xid
        1012 => 29,   // _cid
        1013 => 30,   // _oidvector
        1014 => 1042, // _bpchar
        1015 => 1043, // _varchar
        1016 => 20,   // _int8
        1021 => 700,  // _float4
        1022 => 701,  // _float8
        1028 => 26,   // _oid
        1040 => 829,  // _macaddr
        1041 => 869,  // _inet
        1115 => 1114, // _timestamp
        1182 => 1082, // _date
        1183 => 1083, // _time
        1185 => 1184, // _timestamptz
        1187 => 1186, // _interval
        1231 => 1700, // _numeric
        1270 => 1266, // _timetz
        199 => 114,   // _json
        3807 => 3802, // _jsonb
        2951 => 2950, // _uuid
        143 => 142,   // _xml
        791 => 790,   // _money
        651 => 650,   // _cidr
        775 => 774,   // _macaddr8
        _ => return None,
    })
}
/// `timestamptz` text output, converted to naive UTC like psycopg2 does.
fn decode_timestamptz(text: &str) -> Option<NaiveDateTime> {
    let (naive_part, offset) = match text.rfind(['+', '-']) {
        Some(pos) if pos > 10 => (&text[..pos], &text[pos..]),
        _ => (text, "+00"),
    };
    let dt = parse_datetime(naive_part.trim())?;
    let offset = offset.replace(':', "");
    let hours: i64 = offset[1..3].parse().ok()?;
    let minutes: i64 = if offset.len() >= 5 { offset[3..5].parse().ok()? } else { 0 };
    let mut secs = hours * 3600 + minutes * 60;
    if offset.starts_with('-') {
        secs = -secs;
    }
    dt.checked_sub_signed(ChronoDelta::seconds(secs))
}
// ---------------------------------------------------------------------------
// Cursor
// ---------------------------------------------------------------------------

type BoxedCallback = Box<dyn FnOnce() -> BoxFuture<'static, OdooResult<()>> + Send>;

/// Functions to run before commit / after commit / before rollback / after
/// rollback (`cr.precommit.add(...)` and friends in Python).
#[derive(Default)]
pub struct Callbacks {
    funcs: StdMutex<Vec<BoxedCallback>>,
    /// `Callbacks.data` (tools/misc.py): a dict the callbacks may use to
    /// aggregate data for a transaction; `run()` and `clear()` empty it.
    data: StdMutex<Object>,
}

impl Callbacks {
    pub fn new() -> Self {
        Callbacks::default()
    }

    pub fn add(&self, f: impl FnOnce() -> BoxFuture<'static, OdooResult<()>> + Send + 'static) {
        self.funcs.lock().unwrap_or_else(|p| p.into_inner()).push(Box::new(f));
    }

    pub fn is_empty(&self) -> bool {
        self.funcs.lock().unwrap_or_else(|p| p.into_inner()).is_empty()
    }

    /// `callbacks.data.get(key)` (a copy of the entry).
    pub fn data_get(&self, key: &str) -> Option<Value> {
        self.data.lock().unwrap_or_else(|p| p.into_inner()).get(key).cloned()
    }

    /// `callbacks.data.pop(key)`.
    pub fn data_pop(&self, key: &str) -> Option<Value> {
        self.data.lock().unwrap_or_else(|p| p.into_inner()).shift_remove(key)
    }

    /// `callbacks.data[key] = value`.
    pub fn data_set(&self, key: &str, value: Value) {
        self.data.lock().unwrap_or_else(|p| p.into_inner()).insert(key.to_string(), value);
    }

    /// Run `f` on the whole `data` dict (the `data.setdefault(key, {})`
    /// followed by an in-place update of Python).
    pub fn data_mut<R>(&self, f: impl FnOnce(&mut Object) -> R) -> R {
        let mut data = self.data.lock().unwrap_or_else(|p| p.into_inner());
        f(&mut data)
    }

    /// Run and remove every callback, in order — including the ones added
    /// while running — then clear `data`.
    pub async fn run(&self) -> OdooResult<()> {
        loop {
            let funcs: Vec<BoxedCallback> =
                std::mem::take(&mut *self.funcs.lock().unwrap_or_else(|p| p.into_inner()));
            if funcs.is_empty() {
                break;
            }
            for f in funcs {
                f().await?;
            }
        }
        self.data.lock().unwrap_or_else(|p| p.into_inner()).clear();
        Ok(())
    }

    /// Remove all callbacks and data.
    pub fn clear(&self) {
        self.funcs.lock().unwrap_or_else(|p| p.into_inner()).clear();
        self.data.lock().unwrap_or_else(|p| p.into_inner()).clear();
    }
}

#[cfg(test)]
mod callbacks_tests {
    use super::*;

    /// `Callbacks.data` aggregates values for the callbacks and is cleared
    /// with them (the doctest of tools/misc.py).
    #[tokio::test]
    async fn data_is_shared_with_the_callbacks_and_cleared() {
        let callbacks = Arc::new(Callbacks::new());
        let total = Arc::new(StdMutex::new(0i64));
        {
            let callbacks_in = Arc::clone(&callbacks);
            let total_in = Arc::clone(&total);
            callbacks.add(move || {
                let callbacks = Arc::clone(&callbacks_in);
                Box::pin(async move {
                    let sum = callbacks
                        .data_get("foo")
                        .and_then(|v| v.as_slice().map(|items| items.iter().filter_map(Value::as_i64).sum::<i64>()))
                        .unwrap_or(0);
                    *total_in.lock().unwrap() = sum;
                    Ok(())
                })
            });
        }
        for n in 1..=3 {
            callbacks.data_mut(|data| {
                // `callbacks.data.setdefault('foo', []).append(n)`
                if data.get("foo").is_none() {
                    data.insert("foo".to_string(), Value::Array(Vec::new()));
                }
                if let Some(Value::Array(items)) = data.get_mut("foo") {
                    items.push(Value::Int(n));
                }
            });
        }
        assert!(callbacks.data_get("foo").is_some());
        Arc::clone(&callbacks).run().await.unwrap();
        assert_eq!(*total.lock().unwrap(), 6);
        assert!(callbacks.data_get("foo").is_none());
        assert!(callbacks.is_empty());
    }
}

/// The ORM state attached to a cursor by `registry.cursor()` (`cr.transaction`):
/// what has to be flushed when the cursor commits or opens a savepoint. The
/// base crate only knows it through this trait.
pub trait CursorHooks: Send + Sync {
    /// `transaction.flush()`
    fn flush(&self) -> BoxFuture<'_, ()>;
    fn save_state(&self) -> BoxFuture<'_, ()>;
    fn restore_state(&self) -> BoxFuture<'_, ()>;
    fn merge_state(&self) -> BoxFuture<'_, ()>;
}

fn cursor_closed() -> OdooError {
    OdooError::internal("Cursor already closed")
}

struct CursorInner {
    /// The pooled connection; taken out when the cursor closes so that the
    /// connection goes back to the pool even if handles to the cursor remain.
    client: Option<PoolConnection<Postgres>>,
    in_transaction: bool,
    closed: bool,
    closing: bool,
    /// A null cursor ([`Cursor::null`]): no connection, and every statement
    /// succeeds without doing anything.
    null: bool,
    rows: Vec<Vec<Value>>,
    row_index: usize,
    columns: Vec<(String, Option<u32>)>,
    rowcount: i64,
    now: Option<NaiveDateTime>,
    last_query: Option<String>,
}

/// Runs statements on the pooled connection of a locked `CursorInner`, and puts
/// the connection back when dropped.
struct ClientGuard<'a> {
    inner: &'a mut CursorInner,
    client: Option<PoolConnection<Postgres>>,
}

impl<'a> ClientGuard<'a> {
    /// The cursor state and the connection, as two separate borrows.
    fn parts(&mut self) -> OdooResult<(&mut CursorInner, &mut PoolConnection<Postgres>)> {
        let client = self.client.as_mut().ok_or_else(cursor_closed)?;
        Ok((&mut *self.inner, client))
    }
}

impl Drop for ClientGuard<'_> {
    fn drop(&mut self) {
        self.inner.client = self.client.take();
    }
}

/// The outcome of one `cr.execute()`: the rows and columns of the last
/// statement that returned rows, and the row count of the last statement.
#[derive(Default)]
struct QueryOutput {
    columns: Vec<(String, Option<u32>)>,
    rows: Vec<Vec<Value>>,
    rowcount: i64,
}

/// Run rendered SQL through the simple query protocol (several statements may
/// be separated by `;`, as with psycopg2).
///
/// This is a plain `fn` returning a boxed future with one early-bound lifetime,
/// not an `async fn`: an `async fn` taking `&mut PoolConnection` makes the
/// lifetimes of its future higher-ranked, and callers that must be `Send` (ORM
/// methods are boxed `Send` futures) then fail with "implementation of
/// `Executor` is not general enough".
fn simple_query<'a>(conn: &'a mut PoolConnection<Postgres>, sql: &'a str) -> BoxFuture<'a, OdooResult<QueryOutput>> {
    Box::pin(async move {
        // `Executor` is implemented for `&mut PgConnection`, not for the pooled wrapper
        let conn: &mut PgConnection = &mut *conn;
        let mut out = QueryOutput::default();
        let mut rows_seen = 0usize;
        let mut stream = sqlx::raw_sql(sql).fetch_many(conn);
        while let Some(item) = stream.next().await {
            match item.map_err(|e| OdooError::Sql(SqlError::from(&e)))? {
                // a statement that returned no rows replaces the previous result
                Either::Left(done) => {
                    out.rowcount = done.rows_affected() as i64;
                    if rows_seen == 0 {
                        out.rows.clear();
                        out.columns.clear();
                    }
                    rows_seen = 0;
                }
                Either::Right(row) => {
                    if rows_seen == 0 {
                        out.columns = row
                            .columns()
                            .iter()
                            .map(|c| (c.name().to_string(), c.type_info().oid().map(|oid| oid.0)))
                            .collect();
                        out.rows.clear();
                    }
                    rows_seen += 1;
                    let mut values = Vec::with_capacity(row.columns().len());
                    for (i, col) in row.columns().iter().enumerate() {
                        let raw: PgValueRef = row.try_get_raw(i).map_err(|e| OdooError::Sql(SqlError::from(&e)))?;
                        // as_bytes is an error for NULL
                        let text = match raw.as_bytes() {
                            Ok(bytes) => Some(String::from_utf8_lossy(bytes).into_owned()),
                            Err(_) => None,
                        };
                        values.push(match text {
                            Some(text) => decode_pg_value(col.type_info().oid().map(|oid| oid.0), Some(text.as_ref())),
                            None => Value::Null,
                        });
                    }
                    out.rows.push(values);
                }
            }
        }
        Ok(out)
    })
}

/// Run rendered SQL and discard any result (`BEGIN`, `COMMIT`, `SAVEPOINT`...).
/// It goes through [`simple_query`]: the `execute` method of sqlx is an
/// `async fn` generic over the executor's lifetime, which brings back the
/// "not general enough" error inside a boxed `Send` future.
fn simple_execute<'a>(conn: &'a mut PoolConnection<Postgres>, sql: &'a str) -> BoxFuture<'a, OdooResult<()>> {
    Box::pin(async move {
        simple_query(conn, sql).await.map(|_| ())
    })
}

/// What psycopg2 exposes as `e.pgerror`, `e.pgcode` and `e.diag.*`.
impl From<&sqlx::Error> for SqlError {
    fn from(e: &sqlx::Error) -> Self {
        match e {
            sqlx::Error::Database(db) => {
                let code = db.code().map(|c| c.into_owned()).unwrap_or_default();
                // column, detail and hint are PostgreSQL specifics
                let pg = db.try_downcast_ref::<PgDatabaseError>();
                SqlError {
                    message: db.message().to_string(),
                    kind: crate::exceptions::SqlErrorKind::from_sqlstate(&code),
                    code,
                    constraint_name: db.constraint().map(str::to_string),
                    table_name: db.table().map(str::to_string),
                    column_name: pg.and_then(|e| e.column()).map(str::to_string),
                    detail: pg.and_then(|e| e.detail()).map(str::to_string),
                    hint: pg.and_then(|e| e.hint()).map(str::to_string),
                }
            }
            other => SqlError::client_side(other.to_string()),
        }
    }
}

/// An open transaction to PostgreSQL, the object behind the `cr` variable all
/// over Odoo code. Create it with [`Connection::cursor`].
#[derive(Clone)]
pub struct Cursor {
    inner: Arc<Mutex<CursorInner>>,
    dbname: Arc<str>,
    readonly: bool,
    transaction: Arc<RwLock<Option<Arc<dyn CursorHooks>>>>,
    /// `cr.cache`: a request-scoped cache for repeatable reads; cleared when the
    /// cursor closes.
    pub cache: Arc<StdMutex<HashMap<String, Value>>>,
    pub precommit: Arc<Callbacks>,
    pub postcommit: Arc<Callbacks>,
    pub prerollback: Arc<Callbacks>,
    pub postrollback: Arc<Callbacks>,
}

impl std::fmt::Debug for Cursor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cursor").field("dbname", &self.dbname).field("closed", &self.is_closed()).finish()
    }
}

/// A named savepoint. Roll it back or release it explicitly; releasing runs the
/// pre-commit hooks, as `cr.savepoint()` does.
pub struct Savepoint {
    pub name: String,
    cursor: Cursor,
    closed: bool,
}

impl Savepoint {
    async fn execute(&self, sql: &str) -> OdooResult<()> {
        let mut inner = self.cursor.inner.lock().await;
        if inner.null {
            return Ok(());
        }
        let client = inner.client.take();
        let mut guard = ClientGuard { inner: &mut inner, client };
        let (_, conn) = guard.parts()?;
        simple_execute(conn, sql).await
    }

    /// `ROLLBACK TO SAVEPOINT`, undoing the statements since the savepoint.
    pub async fn rollback(&mut self) -> OdooResult<()> {
        self.execute(&format!("ROLLBACK TO SAVEPOINT {}", quote_identifier(&self.name))).await?;
        self.cursor.precommit.clear();
        if let Some(tx) = self.cursor.transaction() {
            tx.restore_state().await;
        }
        Ok(())
    }

    /// `RELEASE SAVEPOINT`, keeping the statements since the savepoint.
    pub async fn release(&mut self) -> OdooResult<()> {
        if self.closed {
            return Ok(());
        }
        self.cursor.flush().await?;
        self.execute(&format!("RELEASE SAVEPOINT {}", quote_identifier(&self.name))).await?;
        self.closed = true;
        if let Some(tx) = self.cursor.transaction() {
            tx.merge_state().await;
        }
        Ok(())
    }

    /// Close the savepoint: roll back (the default) or release.
    pub async fn close(&mut self, rollback: bool) -> OdooResult<()> {
        if self.closed {
            return Ok(());
        }
        if rollback {
            self.rollback().await?;
        }
        self.release().await
    }
}

impl Cursor {
    pub fn dbname(&self) -> &str {
        &self.dbname
    }

    /// A cursor that has no connection: every query fails with "Cursor already
    /// closed". It lets the ORM code paths that only work on the cache (new
    /// records, onchange, the unit tests of the port) run where no database is
    /// available.
    pub fn detached(dbname: impl AsRef<str>) -> Cursor {
        Cursor::with_inner(
            CursorInner {
                client: None,
                in_transaction: false,
                closed: true,
                closing: true,
                null: false,
                rows: Vec::new(),
                row_index: 0,
                columns: Vec::new(),
                rowcount: 0,
                now: None,
                last_query: None,
            },
            dbname,
        )
    }

    /// A cursor that has no connection but is open: every statement succeeds
    /// without doing anything, and every query selects no row (commit and
    /// rollback are no-ops too). It lets the test harness run code that opens
    /// savepoints or goes through `flush`/`commit` where no database is
    /// available; what it tests is the control flow, never the SQL.
    pub fn null(dbname: impl AsRef<str>) -> Cursor {
        Cursor::with_inner(
            CursorInner {
                client: None,
                in_transaction: false,
                closed: false,
                closing: false,
                null: true,
                rows: Vec::new(),
                row_index: 0,
                columns: Vec::new(),
                rowcount: 0,
                now: None,
                last_query: None,
            },
            dbname,
        )
    }

    fn with_inner(inner: CursorInner, dbname: impl AsRef<str>) -> Cursor {
        Cursor {
            inner: Arc::new(Mutex::new(inner)),
            dbname: Arc::from(dbname.as_ref()),
            readonly: true,
            transaction: Arc::new(RwLock::new(None)),
            cache: Arc::new(StdMutex::new(HashMap::new())),
            precommit: Arc::new(Callbacks::new()),
            postcommit: Arc::new(Callbacks::new()),
            prerollback: Arc::new(Callbacks::new()),
            postrollback: Arc::new(Callbacks::new()),
        }
    }

    /// `cr.transaction = transaction`
    pub fn set_transaction(&self, transaction: Option<Arc<dyn CursorHooks>>) {
        *self.transaction.write().unwrap_or_else(|p| p.into_inner()) = transaction;
    }

    /// `cr.transaction`
    pub fn transaction(&self) -> Option<Arc<dyn CursorHooks>> {
        self.transaction.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// `cr.readonly`
    pub fn is_readonly(&self) -> bool {
        self.readonly
    }

    /// `cr.closed`
    pub fn is_closed(&self) -> bool {
        self.inner.try_lock().map(|g| g.closed).unwrap_or(true)
    }

    /// `cr.execute(query, params)`: run `query` with `%s` placeholders.
    pub async fn execute(&self, query: impl AsRef<str>, params: &[Value]) -> OdooResult<()> {
        let sql = mogrify(query.as_ref(), params)?;
        self.run(&sql).await
    }

    /// `cr.execute(query, params)` with a dict of `%(name)s` parameters.
    pub async fn execute_named(&self, query: impl AsRef<str>, params: &Object) -> OdooResult<()> {
        let sql = mogrify_named(query.as_ref(), params)?;
        self.run(&sql).await
    }

    /// Run already-rendered SQL (no placeholders are looked for).
    pub async fn execute_raw(&self, sql: impl Into<String>) -> OdooResult<()> {
        self.run(&sql.into()).await
    }

    /// `cr.mogrify(query, params)`
    pub fn mogrify(&self, query: impl AsRef<str>, params: &[Value]) -> OdooResult<String> {
        mogrify(query.as_ref(), params)
    }

    async fn run(&self, sql: &str) -> OdooResult<()> {
        let mut inner = self.inner.lock().await;
        if inner.closed {
            return Err(cursor_closed());
        }
        let start = Instant::now();
        inner.last_query = Some(sql.to_string());
        if inner.null {
            // the statement "succeeds" and selects nothing
            inner.in_transaction = true;
            inner.rows = Vec::new();
            inner.row_index = 0;
            inner.columns = Vec::new();
            inner.rowcount = 0;
            return Ok(());
        }
        let client = inner.client.take();
        let mut guard = ClientGuard { inner: &mut inner, client };
        let (state, conn) = guard.parts()?;
        let begin = if self.readonly {
            "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY"
        } else {
            "BEGIN ISOLATION LEVEL REPEATABLE READ READ WRITE"
        };
        let result: OdooResult<QueryOutput> = async {
            if !state.in_transaction {
                simple_execute(conn, begin).await?;
                state.in_transaction = true;
            }
            simple_query(conn, sql).await
        }
        .await;
        drop(guard);
        let out = match result {
            Ok(out) => out,
            Err(err) => {
                log::error!("bad query: {sql}\nERROR: {err}");
                return Err(err);
            }
        };
        inner.rows = out.rows;
        inner.row_index = 0;
        inner.columns = out.columns;
        inner.rowcount = out.rowcount;
        let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
        if log::log_enabled!(log::Level::Debug) {
            log::debug!("[{elapsed_ms:.3} ms] query: {sql}");
        }
        SQL_COUNTER.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    /// `cr.fetchone()`
    pub async fn fetchone(&self) -> OdooResult<Option<Vec<Value>>> {
        let mut inner = self.inner.lock().await;
        Ok(if inner.row_index < inner.rows.len() {
            let row = inner.rows[inner.row_index].clone();
            inner.row_index += 1;
            Some(row)
        } else {
            None
        })
    }

    /// `cr.fetchmany(size)`
    pub async fn fetchmany(&self, size: usize) -> OdooResult<Vec<Vec<Value>>> {
        let mut inner = self.inner.lock().await;
        let end = (inner.row_index + size).min(inner.rows.len());
        let out = inner.rows[inner.row_index..end].to_vec();
        inner.row_index = end;
        Ok(out)
    }

    /// `cr.fetchall()`
    pub async fn fetchall(&self) -> OdooResult<Vec<Vec<Value>>> {
        let mut inner = self.inner.lock().await;
        let start = inner.row_index.min(inner.rows.len());
        let out = inner.rows.drain(start..).collect();
        inner.row_index = 0;
        Ok(out)
    }

    /// `cr.dictfetchone()`
    pub async fn dictfetchone(&self) -> OdooResult<Option<Object>> {
        let mut inner = self.inner.lock().await;
        Ok(if inner.row_index < inner.rows.len() {
            let row = &inner.rows[inner.row_index];
            let out = inner.columns.iter().zip(row).map(|(k, v)| (k.0.clone(), v.clone())).collect();
            inner.row_index += 1;
            Some(out)
        } else {
            None
        })
    }

    /// `cr.dictfetchall()`
    pub async fn dictfetchall(&self) -> OdooResult<Vec<Object>> {
        let names = self.column_names().await;
        Ok(self.fetchall().await?.zip_names(names))
    }

    async fn column_names(&self) -> Vec<String> {
        self.inner.lock().await.columns.iter().map(|(name, _)| name.clone()).collect()
    }

    /// `cr.description`: `(column name, column type)` of the last query.
    pub async fn description(&self) -> Vec<(String, Option<u32>)> {
        self.inner.lock().await.columns.clone()
    }

    /// `cr.rowcount` of the last query.
    pub async fn rowcount(&self) -> i64 {
        self.inner.lock().await.rowcount
    }

    /// The SQL text last executed (with parameters rendered).
    pub async fn last_query(&self) -> Option<String> {
        self.inner.lock().await.last_query.clone()
    }

    /// `cr.now()`: the transaction's timestamp `NOW() AT TIME ZONE 'UTC'`.
    pub async fn now(&self) -> OdooResult<NaiveDateTime> {
        {
            let mut inner = self.inner.lock().await;
            if let Some(now) = inner.now {
                return Ok(now);
            }
            // the null cursor selects no `NOW()`: the UTC clock stands in
            if inner.null {
                let now = chrono::Utc::now().naive_utc();
                inner.now = Some(now);
                return Ok(now);
            }
        }
        self.execute("SELECT (now() AT TIME ZONE 'UTC')", &[]).await?;
        let now = self.fetchone().await?.and_then(|row| row.into_iter().next()).and_then(|v| v.as_datetime());
        let now = now.ok_or_else(|| OdooError::internal("could not fetch NOW() from the database"))?;
        self.inner.lock().await.now = Some(now);
        Ok(now)
    }

    /// `cr.flush()`: flush the ORM and run the pre-commit hooks.
    pub async fn flush(&self) -> OdooResult<()> {
        // A hook may schedule another one or change ORM state: repeat, with a cap.
        for _ in 0..10 {
            if let Some(tx) = self.transaction() {
                tx.flush().await;
            }
            if self.precommit.is_empty() {
                return Ok(());
            }
            self.precommit.run().await?;
        }
        log::warn!("Too many iterations for flushing the cursor!");
        Ok(())
    }

    /// `cr.savepoint(flush)`: open a savepoint.
    pub async fn savepoint(&self, flush: bool) -> OdooResult<Savepoint> {
        if flush {
            self.flush().await?;
            if let Some(tx) = self.transaction() {
                tx.save_state().await;
            }
        }
        let name = format!("sp_{}", uuid::Uuid::new_v4().simple());
        self.execute_raw(format!("SAVEPOINT {}", quote_identifier(&name))).await?;
        Ok(Savepoint { name, cursor: self.clone(), closed: false })
    }

    /// `with cr.savepoint():` — run `body` with its own savepoint, releasing it
    /// when `body` succeeds and rolling it back when it fails.
    pub async fn in_savepoint<F, Fut, T>(&self, body: F) -> OdooResult<T>
    where
        F: FnOnce(Cursor) -> Fut,
        Fut: Future<Output = OdooResult<T>>,
    {
        let mut savepoint = self.savepoint(true).await?;
        match body(self.clone()).await {
            Ok(value) => {
                savepoint.release().await?;
                Ok(value)
            }
            Err(err) => {
                savepoint.close(true).await?;
                Err(err)
            }
        }
    }

    /// `cr.commit()`
    pub async fn commit(&self) -> OdooResult<()> {
        self.flush().await?;
        {
            let mut inner = self.inner.lock().await;
            if inner.closed {
                return Err(cursor_closed());
            }
            let null = inner.null;
            let client = inner.client.take();
            let mut guard = ClientGuard { inner: &mut inner, client };
            if null {
                guard.inner.in_transaction = false;
                guard.inner.now = None;
            } else {
                let (state, conn) = guard.parts()?;
                if state.in_transaction {
                    simple_execute(conn, "COMMIT").await?;
                    state.in_transaction = false;
                    state.now = None;
                }
            }
        }
        self.prerollback.clear();
        self.postrollback.clear();
        if self.postcommit.is_empty() {
            return Ok(());
        }
        self.postcommit.run().await?;
        // the hooks run in a transaction of their own: end it
        self.rollback().await
    }

    /// `cr.rollback()`
    pub async fn rollback(&self) -> OdooResult<()> {
        // After the post-rollback hooks run (in a transaction of their own), one
        // more pass ends that transaction; a failing hook restarts with the
        // hooks cleared. The loop is bounded like any retry.
        for _ in 0..10 {
            self.precommit.clear();
            self.postcommit.clear();
            if let Err(e) = self.prerollback.run().await {
                log::error!("Error during prerollback execution, ignore: {e}");
            }
            self.prerollback.clear();
            {
                let mut inner = self.inner.lock().await;
                if inner.closed {
                    return Ok(());
                }
                if inner.in_transaction {
                    let null = inner.null;
                    let client = inner.client.take();
                    let mut guard = ClientGuard { inner: &mut inner, client };
                    if null {
                        guard.inner.in_transaction = false;
                        guard.inner.now = None;
                    } else {
                        let (state, conn) = guard.parts()?;
                        if state.in_transaction {
                            simple_execute(conn, "ROLLBACK").await?;
                            state.in_transaction = false;
                            state.now = None;
                        }
                    }
                }
            }
            if self.postrollback.is_empty() {
                return Ok(());
            }
            if let Err(e) = self.postrollback.run().await {
                if self.is_closed() {
                    log::error!("Error during postrollback execution, cursor closed: {e}");
                    return Ok(());
                }
                log::error!("Error during postrollback execution, rollback again: {e}");
                self.prerollback.clear();
                self.postrollback.clear();
            }
        }
        Ok(())
    }

    /// `cr.close()`: roll back what is left and give the connection back.
    pub async fn close(&self) -> OdooResult<()> {
        {
            let mut inner = self.inner.lock().await;
            inner.closing = true;
            if inner.closed {
                return Ok(());
            }
        }
        let result = self.rollback().await;
        {
            let mut inner = self.inner.lock().await;
            inner.closed = true;
            // Dropping the client returns the connection to the pool.
            inner.client = None;
            inner.rows.clear();
            inner.columns.clear();
            inner.last_query = None;
        }
        self.cache.lock().unwrap_or_else(|p| p.into_inner()).clear();
        result
    }

    /// `with cr:` — run `body` and commit if it succeeds, roll back otherwise;
    /// the cursor is closed either way.
    pub async fn autoclose<F, Fut, T>(&self, body: F) -> OdooResult<T>
    where
        F: FnOnce(Cursor) -> Fut,
        Fut: Future<Output = OdooResult<T>>,
    {
        let result = body(self.clone()).await;
        match &result {
            Ok(_) => self.commit().await?,
            Err(_) => {
                let _ = self.rollback().await;
            }
        }
        self.close().await?;
        result
    }
}

// ---------------------------------------------------------------------------
// Connections and pools
// ---------------------------------------------------------------------------

/// How to reach a database (`sql_db.connection_info_for`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConnectionInfo {
    /// A full connection URI (`postgresql://...`), when the database was given as one.
    pub uri: Option<String>,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub user: Option<String>,
    pub password: Option<String>,
    pub dbname: Option<String>,
    pub sslmode: String,
    pub application_name: String,
}

/// Parse `db_or_uri` and return the database name and connection parameters.
/// `readonly` selects the `db_replica_*` options.
pub fn connection_info_for(db_or_uri: &str, readonly: bool) -> (String, ConnectionInfo) {
    let config = config::config();
    let mut info = ConnectionInfo { sslmode: "prefer".to_string(), ..Default::default() };
    if db_or_uri.starts_with("postgresql://") || db_or_uri.starts_with("postgres://") {
        info.uri = Some(db_or_uri.to_string());
        // the database name is the path, or the user, or the host
        let rest = &db_or_uri[db_or_uri.find("://").map(|p| p + 3).unwrap_or(0)..];
        let (authority, path) = match rest.find(['/', '?']) {
            Some(p) => (&rest[..p], &rest[p + 1..]),
            None => (rest, ""),
        };
        let path = path.split(['?', '#']).next().unwrap_or("");
        let db_name = if !path.is_empty() {
            path.to_string()
        } else if let Some(at) = authority.rfind('@') {
            authority[..at].split(':').next().unwrap_or("").to_string()
        } else {
            authority.split(':').next().unwrap_or("").to_string()
        };
        info.application_name = app_name();
        return (db_name, info);
    }
    info.dbname = Some(db_or_uri.to_string());
    let host = if readonly { config.db_replica_host.clone().or(config.db_host.clone()) } else { config.db_host.clone() };
    info.host = host;
    let user = if readonly { config.db_replica_user.clone().or(config.db_user.clone()) } else { config.db_user.clone() };
    info.user = user;
    let password =
        if readonly { config.db_replica_password.clone().or(config.db_password.clone()) } else { config.db_password.clone() };
    info.password = password;
    let port = if readonly { config.db_replica_port.or(config.db_port) } else { config.db_port };
    info.port = port.filter(|p| *p > 0 && *p <= 65535).map(|p| p as u16);
    info.sslmode = if readonly { config.db_replica_sslmode.clone() } else { config.db_sslmode.clone() };
    info.application_name = app_name();
    (db_or_uri.to_string(), info)
}

fn app_name() -> String {
    let config = config::config();
    let name = if config.db_app_name.is_empty() { "Odoo".to_string() } else { config.db_app_name.clone() };
    // trimmed at PostgreSQL's NAMEDATALEN default (63)
    name.replace("{pid}", &std::process::id().to_string()).chars().take(63).collect()
}

/// A lightweight instance of a connection to postgres, with its own pool.
pub struct Connection {
    pool: Pool<Postgres>,
    dbname: String,
    info: ConnectionInfo,
    readonly: bool,
}

impl std::fmt::Debug for Connection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Connection").field("dbname", &self.dbname).field("readonly", &self.readonly).finish()
    }
}

impl Connection {
    fn build(dbname: &str, info: ConnectionInfo, readonly: bool) -> OdooResult<Self> {
        let mut options = match &info.uri {
            Some(uri) => uri
                .parse::<PgConnectOptions>()
                .map_err(|e| OdooError::internal(format!("invalid connection URI: {e}")))?,
            None => {
                let mut options = PgConnectOptions::new();
                if let Some(host) = &info.host {
                    options = options.host(host);
                }
                if let Some(port) = info.port {
                    options = options.port(port);
                }
                if let Some(user) = &info.user {
                    options = options.username(user);
                }
                if let Some(password) = &info.password {
                    options = options.password(password);
                }
                if let Some(db) = &info.dbname {
                    options = options.database(db);
                }
                options
            }
        };
        options = options.application_name(&info.application_name);
        // TLS is not available: an `sslmode` other than "disable"/"prefer" is not honoured.
        options = options.ssl_mode(PgSslMode::Disable);
        let maxconn = config::config().db_maxconn.clamp(1, i64::from(u32::MAX)) as u32;
        let pool = PgPoolOptions::new().max_connections(maxconn).connect_lazy_with(options);
        Ok(Connection { pool, dbname: dbname.to_string(), info, readonly })
    }

    pub fn dbname(&self) -> &str {
        &self.dbname
    }

    pub fn is_readonly(&self) -> bool {
        self.readonly
    }

    /// The connection parameters, without the password.
    pub fn info(&self) -> ConnectionInfo {
        let mut info = self.info.clone();
        info.password = None;
        info.uri = None;
        info
    }

    /// Open a cursor (a transaction) on a pooled connection.
    pub async fn cursor(&self, readonly: Option<bool>) -> OdooResult<Cursor> {
        let readonly = match readonly {
            None => self.readonly,
            Some(false) if self.readonly => {
                return Err(OdooError::internal("cannot open a read/write cursor on a read-only connection"));
            }
            Some(v) => v,
        };
        let client = self.pool.acquire().await.map_err(|e| OdooError::Sql(SqlError::client_side(e.to_string())))?;
        Ok(Cursor {
            inner: Arc::new(Mutex::new(CursorInner {
                client: Some(client),
                in_transaction: false,
                closed: false,
                closing: false,
                null: false,
                rows: Vec::new(),
                row_index: 0,
                columns: Vec::new(),
                rowcount: 0,
                now: None,
                last_query: None,
            })),
            dbname: Arc::from(self.dbname.as_str()),
            readonly,
            transaction: Arc::new(RwLock::new(None)),
            cache: Arc::new(StdMutex::new(HashMap::new())),
            precommit: Arc::new(Callbacks::new()),
            postcommit: Arc::new(Callbacks::new()),
            prerollback: Arc::new(Callbacks::new()),
            postrollback: Arc::new(Callbacks::new()),
        })
    }

    /// Close every pooled connection of this database.
    pub async fn close_all(self: Arc<Self>) {
        if let Ok(conn) = Arc::try_unwrap(self) {
            conn.pool.close().await;
        }
    }
}

fn pools() -> &'static StdMutex<HashMap<(String, bool), Arc<Connection>>> {
    static POOLS: OnceLock<StdMutex<HashMap<(String, bool), Arc<Connection>>>> = OnceLock::new();
    POOLS.get_or_init(|| StdMutex::new(HashMap::new()))
}

/// `odoo.db_connect(to, allow_uri=False, readonly=False)`.
pub fn db_connect(to: &str, allow_uri: bool, readonly: bool) -> OdooResult<Arc<Connection>> {
    let (db, info) = connection_info_for(to, readonly);
    if !allow_uri && db != to {
        return Err(OdooError::internal("URI connections not allowed"));
    }
    let mut pools = pools().lock().unwrap_or_else(|p| p.into_inner());
    let key = (db.clone(), readonly);
    if let Some(conn) = pools.get(&key) {
        return Ok(conn.clone());
    }
    let conn = Arc::new(Connection::build(&db, info, readonly)?);
    pools.insert(key, conn.clone());
    Ok(conn)
}

/// `odoo.sql_db.close_db(db_name)`.
pub async fn close_db(db_name: &str) {
    let targets: Vec<Arc<Connection>> = {
        let mut pools = pools().lock().unwrap_or_else(|p| p.into_inner());
        [false, true]
            .iter()
            .filter_map(|readonly| pools.remove(&(db_name.to_string(), *readonly)))
            .collect()
    };
    for conn in targets {
        conn.close_all().await;
    }
}

/// `odoo.sql_db.close_all()`.
pub async fn close_all() {
    let targets: Vec<Arc<Connection>> = {
        let mut pools = pools().lock().unwrap_or_else(|p| p.into_inner());
        std::mem::take(&mut *pools).into_values().collect()
    };
    for conn in targets {
        conn.close_all().await;
    }
}

trait ZipNames {
    fn zip_names(self, names: Vec<String>) -> Vec<Object>;
}

impl ZipNames for Vec<Vec<Value>> {
    fn zip_names(self, names: Vec<String>) -> Vec<Object> {
        self.into_iter().map(|row| names.iter().cloned().zip(row).collect()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literals_like_psycopg2() {
        assert_eq!(render_literal(&Value::Null), "NULL");
        assert_eq!(render_literal(&Value::from(true)), "true");
        assert_eq!(render_literal(&Value::from(12i64)), "12");
        assert_eq!(render_literal(&Value::from(1.5)), "1.5");
        assert_eq!(render_literal(&Value::from(1.0)), "1.0");
        assert_eq!(render_literal(&Value::from("O'Reilly")), "'O''Reilly'");
        assert_eq!(render_literal(&Value::binary(vec![0x41, 0x42])), "'\\x4142'::bytea");
        assert_eq!(render_literal(&Value::from(vec![1i64, 2])), "ARRAY[1, 2]");
        assert_eq!(render_literal(&Value::from(Vec::<i64>::new())), "'{}'");
        assert_eq!(render_literal(&Value::from((1i64, "a"))), "(1, 'a')");
        assert_eq!(render_literal(&Value::Tuple(vec![])), "(NULL)");
    }

    /// `Cursor::null` is open but connection-less: statements succeed and
    /// select nothing, savepoints and commit/rollback are no-ops; the detached
    /// cursor keeps failing with "Cursor already closed".
    #[tokio::test]
    async fn null_cursor_runs_without_a_database() {
        let cr = Cursor::null("test_db");
        assert!(!cr.is_closed());
        cr.execute("SELECT id FROM res_partner", &[]).await.unwrap();
        assert_eq!(cr.fetchone().await.unwrap(), None);
        assert_eq!(cr.last_query().await.as_deref(), Some("SELECT id FROM res_partner"));
        // `now()` has no `NOW()` to read: the UTC clock, memoized like the
        // transaction timestamp
        let now = cr.now().await.unwrap();
        assert_eq!(cr.now().await.unwrap(), now);
        assert!((chrono::Utc::now().naive_utc() - now).num_seconds().abs() < 60);
        let mut sp = cr.savepoint(false).await.unwrap();
        sp.release().await.unwrap();
        let mut sp = cr.savepoint(true).await.unwrap();
        sp.rollback().await.unwrap();
        sp.close(false).await.unwrap();
        cr.commit().await.unwrap();
        cr.rollback().await.unwrap();
        cr.close().await.unwrap();
        assert!(cr.is_closed());
        assert!(cr.execute("SELECT 1", &[]).await.is_err());

        let detached = Cursor::detached("test_db");
        let err = detached.execute("SELECT 1", &[]).await.unwrap_err();
        assert!(err.to_string().contains("Cursor already closed"), "{err}");
    }

    #[test]
    fn mogrify_placeholders() {
        let sql = mogrify(
            "SELECT * FROM t WHERE a = %s AND b IN %s AND n = '100%%' -- %s\n AND c = 'it''s %s' AND d = E'x\\'y %s' AND e = $$ %s $$ AND f = $tag$ %s $tag$ /* %s */ AND g = 'a\\' AND h = \"c%s\"",
            &[Value::from(5i64), Value::from((1i64, 2, 3))],
        )
        .unwrap();
        // `%%` inside a string literal stays as written, as with psycopg2
        assert!(sql.contains("a = 5 AND b IN (1, 2, 3) AND n = '100%%' -- %s"), "{sql}");
        assert!(sql.contains("c = 'it''s %s'"), "{sql}");
        assert!(sql.contains("d = E'x\\'y %s'"), "{sql}");
        assert!(sql.contains("e = $$ %s $$"), "{sql}");
        assert!(sql.contains("f = $tag$ %s $tag$"), "{sql}");
        assert!(sql.contains("/* %s */"), "{sql}");
        assert!(sql.ends_with("h = \"c%s\""), "{sql}");
        assert!(mogrify("SELECT %s, %s", &[Value::from(1i64)]).is_err());
    }

    #[test]
    fn mogrify_with_named_params() {
        let mut params = Object::new();
        params.insert("x".to_string(), Value::from(3i64));
        params.insert("name".to_string(), Value::from("a'b"));
        assert_eq!(mogrify_named("WHERE id = %(x)s AND name = %(name)s", &params).unwrap(), "WHERE id = 3 AND name = 'a''b'");
    }

    #[test]
    fn arrays_and_values() {
        let arr = decode_pg_value(Some(1007), Some("{1,2,NULL,4}"));
        assert_eq!(arr, Value::Array(vec![Value::Int(1), Value::Int(2), Value::Null, Value::Int(4)]));
        let texts = decode_pg_value(Some(1009), Some("{\"a b\",\"c\\\"d\",NULL}"));
        assert_eq!(texts, Value::Array(vec![Value::from("a b"), Value::from("c\"d"), Value::Null]));
        assert_eq!(decode_pg_value(Some(1700), Some("12.50")), Value::from(12.5));
        assert_eq!(decode_pg_value(Some(16), Some("t")), Value::from(true));
        assert_eq!(decode_pg_value(Some(1082), Some("2026-12-21")), Value::Date(NaiveDate::from_ymd_opt(2026, 12, 21).unwrap()));
        let day = NaiveDate::from_ymd_opt(2026, 12, 21).unwrap();
        assert_eq!(
            decode_pg_value(Some(1114), Some("2026-12-21 10:20:30.123456")),
            Value::Datetime(day.and_hms_micro_opt(10, 20, 30, 123456).unwrap())
        );
        // 18:20:30+08 is 10:20:30 UTC
        assert_eq!(
            decode_pg_value(Some(1184), Some("2026-12-21 18:20:30+08")),
            Value::Datetime(day.and_hms_opt(10, 20, 30).unwrap())
        );
        assert_eq!(decode_pg_value(Some(3802), Some(r#"{"a": [1, true]}"#)).to_json(), serde_json::json!({"a": [1, true]}));
        assert_eq!(decode_pg_value(Some(23), Some("x")), Value::from("x"));
        assert_eq!(decode_pg_value(Some(23), None), Value::Null);
        assert_eq!(decode_pg_value(Some(1043), Some("01234")), Value::from("01234"));
    }

    #[test]
    fn interval_like_psycopg2() {
        assert_eq!(parse_interval("1 day 02:03:04").map(|t| t.total_seconds()), Some(93784.0));
        assert_eq!(parse_interval("2 mons 1 days").map(|t| t.days()), Some(61));
        assert_eq!(parse_interval("-1 days +00:00:02").map(|t| t.total_seconds()), Some(-86398.0));
    }

    #[test]
    fn parse_arrays() {
        assert_eq!(parse_pg_array("{}"), Some(vec![]));
        assert_eq!(parse_pg_array("{a,b}"), Some(vec![Some("a".to_string()), Some("b".to_string())]));
        assert_eq!(parse_pg_array("{{1,2},{3}}"), Some(vec![Some("{1,2}".to_string()), Some("{3}".to_string())]));
    }
}
