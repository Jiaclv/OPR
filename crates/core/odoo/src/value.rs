//! Dynamic values — the Rust stand-in for the arbitrary Python values that
//! travel through the ORM (field values, `vals` dicts, domains, RPC payloads).
//!
//! Where Odoo's Python code relies on Python semantics — truthiness, loose
//! numeric equality, `str()`/`int()`/`float()` conversions — the helpers here
//! mirror them, so that ported code can keep the same control flow.

use std::cmp::Ordering;
use std::fmt;
use std::ops::{Add, Neg, Sub};

use base64::Engine as _;
use chrono::{NaiveDate, NaiveDateTime};
use indexmap::IndexMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value as Json;

use crate::exceptions::{OdooError, OdooResult};

pub const DEFAULT_SERVER_DATE_FORMAT: &str = "%Y-%m-%d";
pub const DEFAULT_SERVER_DATETIME_FORMAT: &str = "%Y-%m-%d %H:%M:%S";
pub const DEFAULT_SERVER_TIME_FORMAT: &str = "%H:%M:%S";

/// An ordered `{str: Value}` mapping, the equivalent of a Python `dict`.
pub type Object = IndexMap<String, Value>;

/// The `vals` mapping passed to `create()` / `write()` (a Python `dict`).
pub type Vals = IndexMap<String, Value>;

/// A duration with microsecond resolution, the equivalent of `datetime.timedelta`.
/// Normalized like Python: `days` may be negative, `0 <= seconds < 86400` and
/// `0 <= microseconds < 1000000`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct TimeDelta {
    micros: i64,
}

const MICROS_PER_SEC: i64 = 1_000_000;
const MICROS_PER_DAY: i64 = 86_400 * MICROS_PER_SEC;

impl TimeDelta {
    pub const ZERO: TimeDelta = TimeDelta { micros: 0 };

    pub const fn from_micros(micros: i64) -> Self {
        TimeDelta { micros }
    }

    /// `datetime.timedelta(days=days, seconds=seconds, microseconds=microseconds)`.
    pub fn new(days: i64, seconds: i64, microseconds: i64) -> Self {
        TimeDelta {
            micros: days
                .saturating_mul(MICROS_PER_DAY)
                .saturating_add(seconds.saturating_mul(MICROS_PER_SEC))
                .saturating_add(microseconds),
        }
    }

    /// `timedelta(seconds=secs)`, rounded to whole microseconds like Python.
    pub fn from_seconds_f64(secs: f64) -> Self {
        TimeDelta { micros: (secs * MICROS_PER_SEC as f64).round() as i64 }
    }

    pub fn from_seconds(seconds: i64) -> Self {
        TimeDelta { micros: seconds.saturating_mul(MICROS_PER_SEC) }
    }

    pub fn from_minutes(minutes: i64) -> Self {
        TimeDelta::from_seconds(minutes.saturating_mul(60))
    }

    pub fn from_hours(hours: i64) -> Self {
        TimeDelta::from_minutes(hours.saturating_mul(60))
    }

    pub fn from_days(days: i64) -> Self {
        TimeDelta { micros: days.saturating_mul(MICROS_PER_DAY) }
    }

    pub fn days(&self) -> i64 {
        self.micros.div_euclid(MICROS_PER_DAY)
    }

    pub fn seconds(&self) -> i64 {
        self.micros.rem_euclid(MICROS_PER_DAY) / MICROS_PER_SEC
    }

    pub fn microseconds(&self) -> i64 {
        self.micros.rem_euclid(MICROS_PER_SEC)
    }

    pub fn total_micros(&self) -> i64 {
        self.micros
    }

    pub fn total_seconds(&self) -> f64 {
        self.micros as f64 / MICROS_PER_SEC as f64
    }

    pub fn total_minutes(&self) -> f64 {
        self.total_seconds() / 60.0
    }

    pub fn total_hours(&self) -> f64 {
        self.total_seconds() / 3600.0
    }

    pub fn total_days(&self) -> f64 {
        self.total_seconds() / 86400.0
    }

    pub fn to_chrono(&self) -> chrono::Duration {
        chrono::Duration::microseconds(self.micros.clamp(-i64::MAX / 2, i64::MAX / 2))
    }

    pub fn from_chrono(d: chrono::Duration) -> Self {
        TimeDelta { micros: d.num_microseconds().unwrap_or(i64::MAX) }
    }
}

impl fmt::Display for TimeDelta {
    /// `str(timedelta)`: `[D day[s], ][H]H:MM:SS[.UUUUUU]`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let days = self.days();
        if days != 0 {
            write!(f, "{} day{}, ", days, if days.abs() == 1 { "" } else { "s" })?;
        }
        write!(f, "{}:{:02}:{:02}", self.seconds() / 3600, (self.seconds() / 60) % 60, self.seconds() % 60)?;
        let micros = self.microseconds();
        if micros != 0 {
            write!(f, ".{micros:06}")?;
        }
        Ok(())
    }
}

impl Add for TimeDelta {
    type Output = TimeDelta;
    fn add(self, rhs: TimeDelta) -> TimeDelta {
        TimeDelta { micros: self.micros.saturating_add(rhs.micros) }
    }
}

impl Sub for TimeDelta {
    type Output = TimeDelta;
    fn sub(self, rhs: TimeDelta) -> TimeDelta {
        TimeDelta { micros: self.micros.saturating_sub(rhs.micros) }
    }
}

impl Neg for TimeDelta {
    type Output = TimeDelta;
    fn neg(self) -> TimeDelta {
        TimeDelta { micros: self.micros.saturating_neg() }
    }
}

/// A dynamically typed value.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// Python `None`.
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    /// Python `bytes` (binary fields, file contents).
    Binary(Vec<u8>),
    /// A `date` without time, stored in UTC like Odoo's `fields.Date`.
    Date(NaiveDate),
    /// A naive `datetime`, stored in UTC like Odoo's `fields.Datetime`.
    Datetime(NaiveDateTime),
    Timedelta(TimeDelta),
    /// Python `list`, rendered as `ARRAY[...]` in SQL.
    Array(Vec<Value>),
    /// Python `tuple`, rendered as `(a, b, c)` in SQL (`IN %s`).
    Tuple(Vec<Value>),
    /// Python `dict`.
    Object(Object),
}

/// ORM commands for `one2many` / `many2many` values (`odoo.orm.commands.Command`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Create = 0,
    Update = 1,
    Delete = 2,
    Unlink = 3,
    Link = 4,
    Clear = 5,
    Set = 6,
}

impl Command {
    /// The numeric code, as stored in the first element of a command list.
    pub fn code(self) -> i64 {
        self as i64
    }
}

/// `None`, for `v!` and `vals!` literals: `v!({"note": null})`. It has to be in
/// scope where the macro is used: `use odoo::prelude::*;` brings it.
#[allow(non_upper_case_globals)]
pub const null: Value = Value::Null;

impl From<Command> for Value {
    fn from(c: Command) -> Value {
        Value::Tuple(vec![Value::Int(c.code())])
    }
}

/// Python-like `repr()` of a float (shortest round-trip digits).
pub fn py_float_repr(x: f64) -> String {
    if x.is_nan() {
        return "nan".to_string();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf".to_string() } else { "-inf".to_string() };
    }
    let s = format!("{x:?}");
    match s.split_once('e') {
        Some((m, e)) => {
            let (sign, digits) = match e.strip_prefix('-') {
                Some(d) => ("-", d),
                None => ("+", e),
            };
            let digits = if digits.len() < 2 { format!("0{digits}") } else { digits.to_string() };
            format!("{m}e{sign}{digits}")
        }
        None => s,
    }
}

fn py_str_repr(s: &str) -> String {
    if !s.contains('\'') {
        return format!("'{s}'");
    }
    if !s.contains('"') {
        return format!("\"{s}\"");
    }
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for c in s.chars() {
        if c == '\'' {
            out.push_str("\\'");
        } else {
            out.push(c);
        }
    }
    out.push('\'');
    out
}

fn py_bytes_repr(b: &[u8]) -> String {
    let mut out = String::from("b'");
    for &c in b {
        match c {
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            b'\\' => out.push_str("\\\\"),
            b'\'' => out.push_str("\\'"),
            0x20..=0x7e => out.push(c as char),
            _ => out.push_str(&format!("\\x{c:02x}")),
        }
    }
    out.push('\'');
    out
}

impl Value {
    pub const fn null() -> Value {
        Value::Null
    }

    pub fn object() -> Value {
        Value::Object(Object::new())
    }

    pub fn array() -> Value {
        Value::Array(Vec::new())
    }

    pub fn binary(data: impl Into<Vec<u8>>) -> Value {
        Value::Binary(data.into())
    }

    pub fn from_pairs<K: Into<String>, V: Into<Value>, I: IntoIterator<Item = (K, V)>>(pairs: I) -> Value {
        Value::Object(pairs.into_iter().map(|(k, v)| (k.into(), v.into())).collect())
    }

    pub fn from_vec<V: Into<Value>, I: IntoIterator<Item = V>>(items: I) -> Value {
        Value::Array(items.into_iter().map(Into::into).collect())
    }

    /// Parse a base64 string (the wire format of binary fields) into bytes.
    pub fn from_base64(s: &str) -> OdooResult<Value> {
        base64::engine::general_purpose::STANDARD
            .decode(s.trim())
            .map(Value::Binary)
            .map_err(|e| OdooError::validation(format!("invalid base64: {e}")))
    }

    /// Python type name, for messages.
    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Null => "NoneType",
            Value::Bool(_) => "bool",
            Value::Int(_) => "int",
            Value::Float(_) => "float",
            Value::Str(_) => "str",
            Value::Binary(_) => "bytes",
            Value::Date(_) => "date",
            Value::Datetime(_) => "datetime",
            Value::Timedelta(_) => "timedelta",
            Value::Array(_) => "list",
            Value::Tuple(_) => "tuple",
            Value::Object(_) => "dict",
        }
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }

    /// Python truthiness (`bool(value)`).
    pub fn is_truthy(&self) -> bool {
        match self {
            Value::Null => false,
            Value::Bool(b) => *b,
            Value::Int(i) => *i != 0,
            Value::Float(x) => *x != 0.0,
            Value::Str(s) => !s.is_empty(),
            Value::Binary(b) => !b.is_empty(),
            Value::Date(_) | Value::Datetime(_) => true,
            Value::Timedelta(t) => t.total_micros() != 0,
            Value::Array(a) | Value::Tuple(a) => !a.is_empty(),
            Value::Object(o) => !o.is_empty(),
        }
    }

    pub fn is_number(&self) -> bool {
        matches!(self, Value::Bool(_) | Value::Int(_) | Value::Float(_))
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// An integer, if this value is an `Int`.
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Value::Int(i) => Some(*i),
            _ => None,
        }
    }

    /// A float, if this value is a `Float` or an `Int`.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Float(x) => Some(*x),
            Value::Int(i) => Some(*i as f64),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_binary(&self) -> Option<&[u8]> {
        match self {
            Value::Binary(b) => Some(b.as_slice()),
            _ => None,
        }
    }

    /// Elements of an `Array` or a `Tuple`.
    pub fn as_slice(&self) -> Option<&[Value]> {
        match self {
            Value::Array(a) | Value::Tuple(a) => Some(a.as_slice()),
            _ => None,
        }
    }

    /// Elements of an `Array` (not of a `Tuple`).
    pub fn as_array(&self) -> Option<&Vec<Value>> {
        match self {
            Value::Array(a) => Some(a),
            _ => None,
        }
    }

    pub fn as_array_mut(&mut self) -> Option<&mut Vec<Value>> {
        match self {
            Value::Array(a) => Some(a),
            _ => None,
        }
    }

    pub fn as_object(&self) -> Option<&Object> {
        match self {
            Value::Object(o) => Some(o),
            _ => None,
        }
    }

    pub fn as_object_mut(&mut self) -> Option<&mut Object> {
        match self {
            Value::Object(o) => Some(o),
            _ => None,
        }
    }

    /// A date: `Date` values, the date part of `Datetime` values, or ISO strings.
    pub fn as_date(&self) -> Option<NaiveDate> {
        match self {
            Value::Date(d) => Some(*d),
            Value::Datetime(dt) => Some(dt.date()),
            Value::Str(s) => parse_date(s),
            _ => None,
        }
    }

    /// A datetime: `Datetime` values or strings in server format / ISO 8601.
    pub fn as_datetime(&self) -> Option<NaiveDateTime> {
        match self {
            Value::Datetime(dt) => Some(*dt),
            Value::Str(s) => parse_datetime(s),
            _ => None,
        }
    }

    pub fn as_timedelta(&self) -> Option<TimeDelta> {
        match self {
            Value::Timedelta(t) => Some(*t),
            Value::Int(i) => Some(TimeDelta::from_seconds(*i)),
            Value::Float(f) => Some(TimeDelta::from_seconds_f64(*f)),
            _ => None,
        }
    }

    /// `float(value)`, or `None` where Python would raise.
    pub fn to_f64(&self) -> Option<f64> {
        match self {
            Value::Float(x) => Some(*x),
            Value::Int(i) => Some(*i as f64),
            Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            Value::Str(s) => s.trim().parse::<f64>().ok(),
            _ => None,
        }
    }

    /// `int(value)`, or `None` where Python would raise.
    pub fn to_i64(&self) -> Option<i64> {
        match self {
            Value::Int(i) => Some(*i),
            Value::Bool(b) => Some(*b as i64),
            Value::Float(x) if x.is_finite() => Some(*x as i64),
            Value::Str(s) => {
                let s = s.trim();
                s.parse::<i64>().ok().or_else(|| s.parse::<f64>().ok().filter(|f| f.is_finite()).map(|f| f as i64))
            }
            _ => None,
        }
    }

    /// `bool(value)`.
    pub fn to_bool(&self) -> bool {
        self.is_truthy()
    }

    /// The record id of a `many2one`-style value: an `Int`, or `None` for anything else.
    pub fn to_id(&self) -> Option<i64> {
        self.as_i64()
    }

    /// The record ids of a `one2many`/`many2many`-style value holding plain ids.
    pub fn to_ids(&self) -> Option<Vec<i64>> {
        match self {
            Value::Null => Some(Vec::new()),
            Value::Int(i) => Some(vec![*i]),
            Value::Array(a) | Value::Tuple(a) => a.iter().map(Value::as_i64).collect(),
            _ => None,
        }
    }

    /// `value[key]` on a `dict`, or `value[index]` on a sequence.
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.as_object().and_then(|o| o.get(key))
    }

    pub fn idx(&self, i: usize) -> Option<&Value> {
        self.as_slice().and_then(|s| s.get(i))
    }

    pub fn len(&self) -> Option<usize> {
        match self {
            Value::Str(s) => Some(s.chars().count()),
            Value::Binary(b) => Some(b.len()),
            Value::Array(a) | Value::Tuple(a) => Some(a.len()),
            Value::Object(o) => Some(o.len()),
            _ => None,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == Some(0)
    }

    /// `dict.get(key, default)`.
    pub fn get_or<'a>(&'a self, key: &str, default: &'a Value) -> &'a Value {
        self.get(key).unwrap_or(default)
    }

    /// Insert into an `Object` value (no-op on other types).
    pub fn insert(&mut self, key: impl Into<String>, v: impl Into<Value>) -> &mut Value {
        if let Value::Object(o) = self {
            o.insert(key.into(), v.into());
        }
        self
    }

    /// Append to an `Array` value (no-op on other types).
    pub fn push(&mut self, v: impl Into<Value>) -> &mut Value {
        if let Value::Array(a) = self {
            a.push(v.into());
        }
        self
    }

    /// Python `==`.
    pub fn py_eq(&self, other: &Value) -> bool {
        use Value::*;
        match (self, other) {
            (Null, Null) => true,
            (Int(a), Int(b)) => a == b,
            (a, b) if a.is_number() && b.is_number() => a.to_f64() == b.to_f64(),
            (Str(a), Str(b)) => a == b,
            (Binary(a), Binary(b)) => a == b,
            (Date(a), Date(b)) => a == b,
            (Datetime(a), Datetime(b)) => a == b,
            (Timedelta(a), Timedelta(b)) => a == b,
            (Array(a), Array(b)) | (Tuple(a), Tuple(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.py_eq(y))
            }
            (Object(a), Object(b)) => {
                a.len() == b.len()
                    && a.iter().all(|(k, v)| b.get(k).map(|w| v.py_eq(w)).unwrap_or(false))
            }
            _ => false,
        }
    }

    /// Python `<` / `>` ordering, or `None` where Python would raise `TypeError`.
    pub fn py_cmp(&self, other: &Value) -> Option<Ordering> {
        use Value::*;
        match (self, other) {
            (Int(a), Int(b)) => Some(a.cmp(b)),
            (a, b) if a.is_number() && b.is_number() => a.to_f64().partial_cmp(&b.to_f64()),
            (Str(a), Str(b)) => Some(a.cmp(b)),
            (Binary(a), Binary(b)) => Some(a.cmp(b)),
            (Date(a), Date(b)) => Some(a.cmp(b)),
            (Datetime(a), Datetime(b)) => Some(a.cmp(b)),
            (Timedelta(a), Timedelta(b)) => Some(a.cmp(b)),
            (Array(a), Array(b)) | (Tuple(a), Tuple(b)) => {
                for (x, y) in a.iter().zip(b) {
                    match x.py_cmp(y) {
                        Some(Ordering::Equal) => continue,
                        non_eq => return non_eq,
                    }
                }
                Some(a.len().cmp(&b.len()))
            }
            _ => None,
        }
    }

    /// Python `repr()`.
    pub fn py_repr(&self) -> String {
        match self {
            Value::Str(s) => py_str_repr(s),
            Value::Array(a) => format!("[{}]", a.iter().map(Value::py_repr).collect::<Vec<_>>().join(", ")),
            Value::Tuple(t) => match t.len() {
                0 => "()".to_string(),
                1 => format!("({},)", t[0].py_repr()),
                n => format!("({})", t[..n].iter().map(Value::py_repr).collect::<Vec<_>>().join(", ")),
            },
            Value::Object(o) => format!(
                "{{{}}}",
                o.iter().map(|(k, v)| format!("{}: {}", py_str_repr(k), v.py_repr())).collect::<Vec<_>>().join(", ")
            ),
            other => other.to_string(),
        }
    }

    /// The JSON form sent over RPC. Dates become strings, binaries base64.
    pub fn to_json(&self) -> Json {
        match self {
            Value::Null => Json::Null,
            Value::Bool(b) => Json::Bool(*b),
            Value::Int(i) => Json::Number((*i).into()),
            Value::Float(x) => serde_json::Number::from_f64(*x).map(Json::Number).unwrap_or(Json::Null),
            Value::Str(s) => Json::String(s.clone()),
            Value::Binary(b) => Json::String(base64::engine::general_purpose::STANDARD.encode(b)),
            Value::Date(d) => Json::String(d.to_string()),
            Value::Datetime(dt) => Json::String(dt.format("%Y-%m-%d %H:%M:%S").to_string()),
            Value::Timedelta(t) => Json::String(t.to_string()),
            Value::Array(a) | Value::Tuple(a) => Json::Array(a.iter().map(Value::to_json).collect()),
            Value::Object(o) => Json::Object(o.iter().map(|(k, v)| (k.clone(), v.to_json())).collect()),
        }
    }

    /// From JSON. Numbers that fit in an integer become `Int`, others `Float`.
    pub fn from_json(j: Json) -> Value {
        match j {
            Json::Null => Value::Null,
            Json::Bool(b) => Value::Bool(b),
            Json::Number(n) => {
                if let Some(i) = n.as_i64() {
                    Value::Int(i)
                } else if let Some(u) = n.as_u64() {
                    Value::Float(u as f64)
                } else {
                    Value::Float(n.as_f64().unwrap_or(0.0))
                }
            }
            Json::String(s) => Value::Str(s),
            Json::Array(a) => Value::Array(a.into_iter().map(Value::from_json).collect()),
            Json::Object(o) => Value::Object(o.into_iter().map(|(k, v)| (k, Value::from_json(v))).collect()),
        }
    }

    pub fn serde_from<T: serde::Serialize>(value: &T) -> Value {
        Value::from_json(serde_json::to_value(value).unwrap_or(Json::Null))
    }

    pub fn serde_to<T: serde::de::DeserializeOwned>(&self) -> OdooResult<T> {
        let json = self.to_json();
        serde_json::from_value(json).map_err(|e| OdooError::internal(format!("cannot convert value: {e}")))
    }
}

impl fmt::Display for Value {
    /// Python `str()`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Null => f.write_str("None"),
            Value::Bool(b) => f.write_str(if *b { "True" } else { "False" }),
            Value::Int(i) => write!(f, "{i}"),
            Value::Float(x) => f.write_str(&py_float_repr(*x)),
            Value::Str(s) => f.write_str(s),
            Value::Binary(b) => f.write_str(&py_bytes_repr(b)),
            Value::Date(d) => write!(f, "{d}"),
            Value::Datetime(dt) => write!(f, "{}", dt.format("%Y-%m-%d %H:%M:%S")),
            Value::Timedelta(t) => write!(f, "{t}"),
            Value::Array(_) | Value::Tuple(_) | Value::Object(_) => f.write_str(&self.py_repr()),
        }
    }
}

/// `%Y-%m-%d`, also accepting a full ISO datetime string.
pub fn parse_date(s: &str) -> Option<NaiveDate> {
    let s = s.trim();
    NaiveDate::parse_from_str(s, "%Y-%m-%d")
        .ok()
        .or_else(|| parse_datetime(s).map(|dt| dt.date()))
}

/// Server format `%Y-%m-%d %H:%M:%S`, ISO 8601 with `T`, with or without seconds.
pub fn parse_datetime(s: &str) -> Option<NaiveDateTime> {
    let s = s.trim();
    for fmt in ["%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M", "%Y-%m-%dT%H:%M", "%Y-%m-%d"] {
        if let Ok(dt) = NaiveDateTime::parse_from_str(s, fmt) {
            return Some(dt);
        }
    }
    None
}

fn type_err(expected: &str, got: &Value) -> OdooError {
    OdooError::internal(format!("expected {expected}, got {}", got.py_repr()))
}

/// Loose extraction of typed data from a `Value` (returns an error for other types).
pub trait FromValue: Sized {
    fn from_value(v: &Value) -> OdooResult<Self>;
}

impl FromValue for Value {
    fn from_value(v: &Value) -> OdooResult<Self> {
        Ok(v.clone())
    }
}

impl FromValue for String {
    fn from_value(v: &Value) -> OdooResult<Self> {
        match v {
            Value::Str(s) => Ok(s.clone()),
            Value::Null => Err(type_err("str", v)),
            other => Ok(other.to_string()),
        }
    }
}

impl FromValue for bool {
    fn from_value(v: &Value) -> OdooResult<Self> {
        match v {
            Value::Bool(b) => Ok(*b),
            Value::Int(i) => Ok(*i != 0),
            Value::Float(x) => Ok(*x != 0.0),
            _ => Err(type_err("bool", v)),
        }
    }
}

impl FromValue for i64 {
    fn from_value(v: &Value) -> OdooResult<Self> {
        v.to_i64().ok_or_else(|| type_err("int", v))
    }
}

impl FromValue for i32 {
    fn from_value(v: &Value) -> OdooResult<Self> {
        i64::from_value(v)
            .and_then(|i| i32::try_from(i).map_err(|_| OdooError::internal(format!("{i} does not fit in i32"))))
    }
}

impl FromValue for f64 {
    fn from_value(v: &Value) -> OdooResult<Self> {
        v.to_f64().ok_or_else(|| type_err("float", v))
    }
}

impl FromValue for Vec<Value> {
    fn from_value(v: &Value) -> OdooResult<Self> {
        match v {
            Value::Array(a) | Value::Tuple(a) => Ok(a.clone()),
            Value::Null => Ok(Vec::new()),
            _ => Err(type_err("list", v)),
        }
    }
}

impl FromValue for Vec<i64> {
    fn from_value(v: &Value) -> OdooResult<Self> {
        let items = Vec::<Value>::from_value(v)?;
        items.iter().map(|x| i64::from_value(x).map_err(|_| type_err("list[int]", v))).collect()
    }
}

impl FromValue for Vec<String> {
    fn from_value(v: &Value) -> OdooResult<Self> {
        let items = Vec::<Value>::from_value(v)?;
        items.iter().map(String::from_value).collect()
    }
}

impl FromValue for Vec<u8> {
    fn from_value(v: &Value) -> OdooResult<Self> {
        match v {
            Value::Binary(b) => Ok(b.clone()),
            Value::Str(s) => match Value::from_base64(s)? {
                Value::Binary(b) => Ok(b),
                _ => unreachable!(),
            },
            Value::Null => Ok(Vec::new()),
            _ => Err(type_err("bytes", v)),
        }
    }
}

impl FromValue for NaiveDate {
    fn from_value(v: &Value) -> OdooResult<Self> {
        v.as_date().ok_or_else(|| type_err("date", v))
    }
}

impl FromValue for NaiveDateTime {
    fn from_value(v: &Value) -> OdooResult<Self> {
        v.as_datetime().ok_or_else(|| type_err("datetime", v))
    }
}

impl FromValue for TimeDelta {
    fn from_value(v: &Value) -> OdooResult<Self> {
        v.as_timedelta().ok_or_else(|| type_err("timedelta", v))
    }
}

impl<T: FromValue> FromValue for Option<T> {
    fn from_value(v: &Value) -> OdooResult<Self> {
        match v {
            Value::Null => Ok(None),
            other => T::from_value(other).map(Some),
        }
    }
}

impl<T: FromValue> FromValue for IndexMap<String, T> {
    fn from_value(v: &Value) -> OdooResult<Self> {
        let obj = v.as_object().ok_or_else(|| type_err("dict", v))?;
        obj.iter().map(|(k, x)| Ok((k.clone(), T::from_value(x)?))).collect()
    }
}

/// `dict`-style typed access on `Object` and on `Value::Object`.
///
/// ```
/// # use odoo::prelude::*;
/// # fn main() -> odoo::OdooResult<()> {
/// let v = vals! {"name": "desk", "qty": 2, "note": null};
/// assert_eq!(v.str("name")?, "desk");
/// assert_eq!(v.int("qty")?, 2);
/// assert!(v.str("qty").is_err());       // not a string
/// assert!(v.str("missing").is_err());   // required accessors need the key
/// assert_eq!(v.opt_str("note")?, None); // optional accessors accept a missing or null key
/// # let _: Value = v.into(); Ok(())
/// # }
/// ```
pub trait ObjectExt {
    /// `d.get(key)`.
    fn get(&self, key: &str) -> Option<&Value>;

    fn contains_key(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    /// A required value of any type implementing [`FromValue`].
    fn val<T: FromValue>(&self, key: &str) -> OdooResult<T> {
        match self.get(key) {
            Some(v) => T::from_value(v),
            None => Err(OdooError::internal(format!("missing key '{key}'"))),
        }
    }

    /// An optional value: `None` when the key is missing or `null`.
    fn opt<T: FromValue>(&self, key: &str) -> OdooResult<Option<T>> {
        match self.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => T::from_value(v).map(Some),
        }
    }

    fn str(&self, key: &str) -> OdooResult<&str> {
        self.get(key).and_then(Value::as_str).ok_or_else(|| self.mismatch(key, "str"))
    }

    fn string(&self, key: &str) -> OdooResult<String> {
        String::from_value(self.req(key)?).map_err(|_| self.mismatch(key, "str"))
    }

    fn int(&self, key: &str) -> OdooResult<i64> {
        self.get(key).and_then(Value::to_i64).ok_or_else(|| self.mismatch(key, "int"))
    }

    fn float(&self, key: &str) -> OdooResult<f64> {
        self.get(key).and_then(Value::to_f64).ok_or_else(|| self.mismatch(key, "float"))
    }

    fn bool(&self, key: &str) -> OdooResult<bool> {
        match self.get(key) {
            Some(v @ (Value::Bool(_) | Value::Int(_) | Value::Float(_))) => Ok(v.is_truthy()),
            _ => Err(self.mismatch(key, "bool")),
        }
    }

    /// A list of record ids (`[1, 2, 3]`), or an empty list for `null`.
    fn ids(&self, key: &str) -> OdooResult<Vec<i64>> {
        self.get(key).and_then(Value::to_ids).ok_or_else(|| self.mismatch(key, "list of ids"))
    }

    /// Elements of a list or tuple value.
    fn array(&self, key: &str) -> OdooResult<&[Value]> {
        self.get(key).and_then(Value::as_slice).ok_or_else(|| self.mismatch(key, "list"))
    }

    fn object(&self, key: &str) -> OdooResult<&Object> {
        self.get(key).and_then(Value::as_object).ok_or_else(|| self.mismatch(key, "dict"))
    }

    fn date(&self, key: &str) -> OdooResult<NaiveDate> {
        self.get(key).and_then(Value::as_date).ok_or_else(|| self.mismatch(key, "date"))
    }

    fn datetime(&self, key: &str) -> OdooResult<NaiveDateTime> {
        self.get(key).and_then(Value::as_datetime).ok_or_else(|| self.mismatch(key, "datetime"))
    }

    fn binary(&self, key: &str) -> OdooResult<&[u8]> {
        self.get(key).and_then(Value::as_binary).ok_or_else(|| self.mismatch(key, "bytes"))
    }

    fn opt_str(&self, key: &str) -> OdooResult<Option<&str>> {
        match self.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => v.as_str().map(Some).ok_or_else(|| self.mismatch(key, "str")),
        }
    }

    fn opt_string(&self, key: &str) -> OdooResult<Option<String>> {
        match self.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => v.as_str().map(|s| Some(s.to_string())).ok_or_else(|| self.mismatch(key, "str")),
        }
    }

    fn opt_int(&self, key: &str) -> OdooResult<Option<i64>> {
        match self.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => v.to_i64().map(Some).ok_or_else(|| self.mismatch(key, "int")),
        }
    }

    fn opt_float(&self, key: &str) -> OdooResult<Option<f64>> {
        match self.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => v.to_f64().map(Some).ok_or_else(|| self.mismatch(key, "float")),
        }
    }

    fn opt_bool(&self, key: &str) -> OdooResult<Option<bool>> {
        match self.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(v @ (Value::Bool(_) | Value::Int(_) | Value::Float(_))) => Ok(Some(v.is_truthy())),
            Some(_) => Err(self.mismatch(key, "bool")),
        }
    }

    fn req(&self, key: &str) -> OdooResult<&Value> {
        self.get(key).ok_or_else(|| OdooError::internal(format!("missing key '{key}'")))
    }

    fn mismatch(&self, key: &str, expected: &str) -> OdooError {
        let got = self.get(key).map(|v| v.py_repr()).unwrap_or_else(|| "<missing>".to_string());
        OdooError::internal(format!("'{key}': expected {expected}, got {got}"))
    }
}

impl ObjectExt for Object {
    fn get(&self, key: &str) -> Option<&Value> {
        IndexMap::get(self, key)
    }
}

impl ObjectExt for Value {
    fn get(&self, key: &str) -> Option<&Value> {
        self.as_object().and_then(|o| o.get(key))
    }
}

/// Build a [`Value`] literal:
///
/// * `v!({...})` — a dict: `v!({"name": "desk", "qty": 2})`, also `v!{{..}}`
/// * `v!([...])` — a list: `v!([1, "two", v!({"k": null})])`
/// * `v!(null)` — `None`
/// * `v!(expr)` — anything convertible
///
/// Keys are string literals and values are expressions. A nested dict or list
/// must itself be wrapped in `v!(...)`, because Rust would otherwise parse
/// `{..}`/`[..]` as code.
///
/// `None` inside a literal is written `null`, which is the constant
/// [`odoo::value::null`] and therefore has to be in scope (`use odoo::prelude::*;`).
#[macro_export]
macro_rules! v {
    (null) => { $crate::value::Value::Null };
    ({}) => { $crate::value::Value::object() };
    ([]) => { $crate::value::Value::array() };
    ( { $( $k:literal : $val:expr ),* $(,)? } ) => {
        $crate::value::Value::Object($crate::__odoo_pairs!( $( $k : $val ),* ))
    };
    ( [ $( $e:expr ),* $(,)? ] ) => {
        $crate::value::Value::Array(vec![ $( $crate::value::Value::from($e) ),* ])
    };
    ( $e:expr ) => { $crate::value::Value::from($e) };
}

/// Build a [`Vals`] (ordered field → value map) for `create()` / `write()`:
/// `vals!{"name": "desk"}` or `vals!({"name": "desk"})`. Values follow the
/// same rules as in [`v!`]; `null` has to be in scope (`use odoo::prelude::*;`).
#[macro_export]
macro_rules! vals {
    ({}) => { $crate::value::Object::new() };
    () => { $crate::value::Object::new() };
    ( { $( $k:literal : $val:expr ),* $(,)? } ) => { $crate::__odoo_pairs!( $( $k : $val ),* ) };
    ( $( $k:literal : $val:expr ),* $(,)? ) => { $crate::__odoo_pairs!( $( $k : $val ),* ) };
}

/// `"key": value` pairs → [`Object`]; the body shared by [`v!`] and [`vals!`].
#[doc(hidden)]
#[macro_export]
macro_rules! __odoo_pairs {
    ( $( $k:literal : $val:expr ),* $(,)? ) => {{
        #[allow(unused_mut)]
        let mut __o = $crate::value::Object::new();
        $( __o.insert(($k).to_string(), $crate::value::Value::from($val)); )*
        __o
    }};
}

macro_rules! impl_from_num {
    ($($t:ty),*) => {$(
        impl From<$t> for Value {
            fn from(x: $t) -> Value {
                Value::Int(x as i64)
            }
        }
    )*};
}

impl_from_num!(i32, u32, i16, u16, i8, u8, usize);

impl From<i64> for Value {
    fn from(x: i64) -> Value {
        Value::Int(x)
    }
}

impl From<u64> for Value {
    fn from(x: u64) -> Value {
        match i64::try_from(x) {
            Ok(i) => Value::Int(i),
            Err(_) => Value::Float(x as f64),
        }
    }
}

impl From<f64> for Value {
    fn from(x: f64) -> Value {
        Value::Float(x)
    }
}

impl From<f32> for Value {
    fn from(x: f32) -> Value {
        Value::Float(x as f64)
    }
}

impl From<bool> for Value {
    fn from(x: bool) -> Value {
        Value::Bool(x)
    }
}

impl From<&str> for Value {
    fn from(s: &str) -> Value {
        Value::Str(s.to_string())
    }
}

impl From<String> for Value {
    fn from(s: String) -> Value {
        Value::Str(s)
    }
}

impl From<&String> for Value {
    fn from(s: &String) -> Value {
        Value::Str(s.clone())
    }
}

impl From<&[u8]> for Value {
    fn from(b: &[u8]) -> Value {
        Value::Binary(b.to_vec())
    }
}

impl From<&Vec<u8>> for Value {
    fn from(b: &Vec<u8>) -> Value {
        Value::Binary(b.clone())
    }
}

impl From<()> for Value {
    fn from(_: ()) -> Value {
        Value::Null
    }
}

impl From<Object> for Value {
    fn from(o: Object) -> Value {
        Value::Object(o)
    }
}

impl<T: Into<Value>> From<Vec<T>> for Value {
    fn from(items: Vec<T>) -> Value {
        Value::Array(items.into_iter().map(Into::into).collect())
    }
}

impl<T: Into<Value>> From<Option<T>> for Value {
    fn from(o: Option<T>) -> Value {
        match o {
            Some(v) => v.into(),
            None => Value::Null,
        }
    }
}

impl From<NaiveDate> for Value {
    fn from(d: NaiveDate) -> Value {
        Value::Date(d)
    }
}

impl From<NaiveDateTime> for Value {
    fn from(dt: NaiveDateTime) -> Value {
        Value::Datetime(dt)
    }
}

impl From<TimeDelta> for Value {
    fn from(t: TimeDelta) -> Value {
        Value::Timedelta(t)
    }
}

impl From<Json> for Value {
    fn from(j: Json) -> Value {
        Value::from_json(j)
    }
}

macro_rules! impl_from_tuple {
    ($(($($T:ident $idx:tt),+))*) => {$(
        impl<$($T: Into<Value>),+> From<($($T,)+)> for Value {
            fn from(t: ($($T,)+)) -> Value {
                Value::Tuple(vec![$( t.$idx.into() ),+])
            }
        }
    )*};
}

impl_from_tuple! {
    (A 0)
    (A 0, B 1)
    (A 0, B 1, C 2)
    (A 0, B 1, C 2, D 3)
    (A 0, B 1, C 2, D 3, E 4)
}

impl From<&[(&str, Value)]> for Value {
    fn from(pairs: &[(&str, Value)]) -> Value {
        Value::from_pairs(pairs.iter().map(|(k, v)| ((*k).to_string(), v.clone())))
    }
}

impl Serialize for Value {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.to_json().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Value {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Value, D::Error> {
        Ok(Value::from_json(Json::deserialize(deserializer)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truthiness_and_conversions() {
        assert!(!Value::Null.is_truthy());
        assert!(!Value::Int(0).is_truthy());
        assert!(Value::Int(-1).is_truthy());
        assert!(!Value::Str(String::new()).is_truthy());
        assert!(Value::from("x").is_truthy());
        assert_eq!(Value::from(" 12.5 ").to_f64(), Some(12.5));
        assert_eq!(Value::from("7").to_i64(), Some(7));
        assert_eq!(Value::from(7.9).to_i64(), Some(7));
        assert_eq!(Value::from(true).to_i64(), Some(1));
        assert_eq!(Value::from("x").to_i64(), None);
    }

    #[test]
    fn python_equality() {
        assert!(Value::from(true).py_eq(&Value::from(1)));
        assert!(Value::from(1).py_eq(&Value::from(1.0)));
        assert!(!Value::from(1).py_eq(&Value::from("1")));
        assert!(!Value::Array(vec![]).py_eq(&Value::Tuple(vec![])));
    }

    #[test]
    fn literals() {
        let v = v!({"name": "a", "n": 3, "f": 1.5, "b": true, "x": null, "l": v!([1, "two", v!({"k": null})]), "t": null, "s": String::from("y")});
        assert_eq!(v.str("name").unwrap(), "a");
        assert_eq!(v.int("n").unwrap(), 3);
        assert_eq!(v.float("f").unwrap(), 1.5);
        assert!(v.bool("b").unwrap());
        assert!(v.get("x").unwrap().is_null());
        assert_eq!(v.array("l").unwrap().len(), 3);
        assert_eq!(v.to_json()["l"][2]["k"], Json::Null);
        assert_eq!(v.str("s").unwrap(), "y");
        let vv: Value = v!([1, 2]).into();
        assert_eq!(vv, Value::Array(vec![Value::Int(1), Value::Int(2)]));
    }

    #[test]
    fn timedelta_like_python() {
        assert_eq!(TimeDelta::new(1, 0, 0).to_string(), "1 day, 0:00:00");
        assert_eq!(TimeDelta::new(2, 3 * 3600, 500000).to_string(), "2 days, 3:00:00.500000");
        assert_eq!(TimeDelta::from_seconds(3725).to_string(), "1:02:05");
        let t = TimeDelta::new(-1, 2, 0);
        assert_eq!((t.days(), t.seconds(), t.microseconds()), (-1, 2, 0));
        assert_eq!(t.to_string(), "-1 day, 0:00:02");
    }

    #[test]
    fn display_like_python() {
        assert_eq!(Value::from(true).to_string(), "True");
        assert_eq!(Value::from(1.0).to_string(), "1.0");
        assert_eq!(Value::from("a'b").py_repr(), "\"a'b\"");
        assert_eq!(Value::from((1, "x")).py_repr(), "(1, 'x')");
        assert_eq!(Value::Null.to_string(), "None");
    }
}
