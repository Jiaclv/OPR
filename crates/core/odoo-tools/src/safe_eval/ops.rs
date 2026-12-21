//! Operators of the Python subset accepted by `safe_eval` (unit: tools-c).
//!
//! The `BINARY_*`/`INPLACE_*`/`UNARY_*`/`COMPARE_OP` semantics of CPython on
//! `Value`s: Python-int division/modulo signs, `%`-formatting of strings,
//! `str * int` repetition, date/time arithmetic, `_safe_pow`'s exponent
//! limit, and the `ZeroDivisionError` messages.

use super::ast::{BinOpKind, CmpOpKind, UnaryOpKind};
use super::builtins::py_repr_of;
use super::eval::{dict_key, EvalResult, marked, marker, M_RANGE, M_STRUCT_TIME};
use super::runtime::{py_error, PyError, PyExceptionKind};
use chrono::{Datelike, NaiveDate, NaiveDateTime, Timelike};
use odoo::prelude::*;

fn type_err(operation: &str, a: &Value, b: &Value) -> PyError {
    py_error(
        PyExceptionKind::TypeError,
        format!(
            "unsupported operand type(s) for {operation}: '{}' and '{}'",
            Value::type_name(a),
            Value::type_name(b)
        ),
    )
}

impl PyError {
    /// Note the augmented form of an operator in the message.
    fn with_verb(mut self, verb: &str) -> PyError {
        if verb == "augmented" {
            self.message = self.message.replace(" for ", " for augmented ");
        }
        self
    }
}

fn zero_div(message: &str) -> PyError {
    py_error(PyExceptionKind::ZeroDivisionError, message)
}

/// Python `//` (floor division).
fn py_floordiv_i64(a: i64, b: i64) -> EvalResult<i64> {
    if b == 0 {
        return Err(zero_div("integer division or modulo by zero"));
    }
    Ok(a.div_euclid(b))
}

/// Python `%` for integers (sign of the divisor).
fn py_mod_i64(a: i64, b: i64) -> EvalResult<i64> {
    if b == 0 {
        return Err(zero_div("integer division or modulo by zero"));
    }
    Ok(a.rem_euclid(b))
}

fn py_floordiv_f64(a: f64, b: f64) -> EvalResult<f64> {
    if b == 0.0 {
        return Err(zero_div("float floor division by zero"));
    }
    Ok((a / b).floor())
}

fn py_mod_f64(a: f64, b: f64) -> EvalResult<f64> {
    if b == 0.0 {
        return Err(zero_div("float modulo"));
    }
    let r = a - (a / b).floor() * b;
    Ok(r)
}

/// `_safe_pow` of `expression.py` + `BINARY_OP` pow semantics.
pub fn py_pow(a: &Value, b: &Value) -> EvalResult<Value> {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => {
            if *y > 1024 {
                return Err(py_error(PyExceptionKind::ValueError, "Exponent too large"));
            }
            if *y < 0 {
                let base = *x as f64;
                let exp = *y as f64;
                return pow_floats(base, exp);
            }
            checked_pow_i64(*x, *y as u32)
        }
        _ => {
            let x = a
                .as_f64()
                .ok_or_else(|| type_err("** or pow()", a, b))?;
            let y = b
                .as_f64()
                .ok_or_else(|| type_err("** or pow()", a, b))?;
            pow_floats(x, y)
        }
    }
}

fn checked_pow_i64(x: i64, y: u32) -> EvalResult<Value> {
    if x == 0 && y == 0 {
        return Ok(Value::Int(1));
    }
    if x == 0 {
        return Ok(Value::Int(0));
    }
    let mut result: i64 = 1;
    let mut base = x;
    let mut exp = y;
    while exp > 0 {
        if exp & 1 == 1 {
            result = result.checked_mul(base).ok_or_else(|| {
                py_error(PyExceptionKind::OverflowError, "integer result too large (64-bit)")
            })?;
        }
        exp >>= 1;
        if exp > 0 {
            base = base.checked_mul(base).ok_or_else(|| {
                py_error(PyExceptionKind::OverflowError, "integer result too large (64-bit)")
            })?;
        }
    }
    Ok(Value::Int(result))
}

fn pow_floats(x: f64, y: f64) -> EvalResult<Value> {
    if x == 0.0 && y < 0.0 {
        return Err(zero_div("0.0 cannot be raised to a negative power"));
    }
    if x < 0.0 && y.fract() != 0.0 {
        // Python returns a complex number here
        return Err(py_error(
            PyExceptionKind::TypeError,
            format!(
                "Complex numbers are not supported ({} ** {})",
                Value::Float(x).py_repr(),
                Value::Float(y).py_repr()
            ),
        ));
    }
    Ok(Value::Float(x.powf(y)))
}

/// timedelta arithmetic helper (strict: only `Value::Timedelta`, not numbers).
fn timedelta_of(v: &Value) -> Option<TimeDelta> {
    match v {
        Value::Timedelta(t) => Some(*t),
        _ => None,
    }
}

fn add_dates(a: &Value, b: &Value) -> Option<EvalResult<Value>> {
    // datetime + timedelta, date + timedelta, timedelta + datetime/date
    if let Some(td) = timedelta_of(b) {
        match a {
            Value::Datetime(dt) => {
                Some(Ok(Value::Datetime(*dt + td.to_chrono())))
            }
            Value::Date(d) => Some(Ok(Value::Date(*d + td.to_chrono()))),
            _ => None,
        }
    } else if let Some(td) = timedelta_of(a) {
        match b {
            Value::Datetime(dt) => Some(Ok(Value::Datetime(*dt + td.to_chrono()))),
            Value::Date(d) => Some(Ok(Value::Date(*d + td.to_chrono()))),
            _ => None,
        }
    } else {
        None
    }
}

fn sub_dates(a: &Value, b: &Value) -> Option<EvalResult<Value>> {
    match (a, b) {
        (Value::Datetime(x), Value::Datetime(y)) => {
            Some(Ok(Value::Timedelta(TimeDelta::from_chrono(*x - *y))))
        }
        (Value::Datetime(x), Value::Timedelta(td)) => {
            Some(Ok(Value::Datetime(*x - td.to_chrono())))
        }
        (Value::Date(x), Value::Date(y)) => {
            Some(Ok(Value::Timedelta(TimeDelta::from_chrono(
                chrono::Duration::days(x.signed_duration_since(*y).num_days()),
            ))))
        }
        (Value::Date(x), Value::Timedelta(td)) => Some(Ok(Value::Date(*x - td.to_chrono()))),
        (Value::Timedelta(x), Value::Timedelta(y)) => {
            Some(Ok(Value::Timedelta(*x - *y)))
        }
        _ => None,
    }
}

fn numbers(a: &Value, b: &Value) -> Option<(f64, f64)> {
    if a.is_number() && b.is_number() {
        Some((a.as_f64().unwrap_or(0.0), b.as_f64().unwrap_or(0.0)))
    } else {
        None
    }
}

fn both_int(a: &Value, b: &Value) -> Option<(i64, i64)> {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => Some((*x, *y)),
        (Value::Bool(x), Value::Bool(y)) => Some((*x as i64, *y as i64)),
        (Value::Int(x), Value::Bool(y)) => Some((*x, *y as i64)),
        (Value::Bool(x), Value::Int(y)) => Some((*x as i64, *y)),
        _ => None,
    }
}

/// `BINARY_OP` / `INPLACE_<op>`.
pub fn bin_op(op: BinOpKind, a: &Value, b: &Value, inplace: bool) -> EvalResult<Value> {
    use BinOpKind::*;
    let verb = if inplace { "augmented" } else { "binary" };
    match op {
        Add => add(a, b, verb),
        Sub => sub(a, b, verb),
        Mult => mul(a, b, verb),
        Div => div(a, b, verb),
        FloorDiv => floordiv(a, b, verb),
        Mod => modulo(a, b, verb),
        Pow => py_pow(a, b),
        MatMult => Err(py_error(
            PyExceptionKind::ValueError,
            "forbidden opcode(s): BINARY_OP (matrix multiply)",
        )),
        LShift => shift(a, b, true),
        RShift => shift(a, b, false),
        BitAnd => bit_op(a, b, "|and|", |x, y| x & y),
        BitOr => bit_op(a, b, "|or|", |x, y| x | y),
        BitXor => bit_op(a, b, "^", |x, y| x ^ y),
    }
}

fn add(a: &Value, b: &Value, verb: &str) -> EvalResult<Value> {
    if let Some(r) = add_dates(a, b) {
        return r;
    }
    // datetime + relativedelta, relativedelta + datetime, rd + rd
    if let Some(r) = super::builtins::try_add_relativedelta(a, b, 1) {
        return r;
    }
    if let Some((x, y)) = both_int(a, b) {
        return x
            .checked_add(y)
            .map(Value::Int)
            .ok_or_else(|| overflow(x, y, "addition"));
    }
    if let Some((x, y)) = numbers(a, b) {
        return Ok(Value::Float(x + y));
    }
    match (a, b) {
        (Value::Str(x), Value::Str(y)) => Ok(Value::Str(format!("{x}{y}"))),
        (Value::Array(x), Value::Array(y)) => {
            let mut out = x.clone();
            out.extend(y.iter().cloned());
            Ok(Value::Array(out))
        }
        (Value::Tuple(x), Value::Tuple(y)) => {
            let mut out = x.clone();
            out.extend(y.iter().cloned());
            Ok(Value::Tuple(out))
        }
        (Value::Timedelta(x), Value::Timedelta(y)) => Ok(Value::Timedelta(*x + *y)),
        (Value::Binary(x), Value::Binary(y)) => {
            let mut out = x.clone();
            out.extend_from_slice(y);
            Ok(Value::Binary(out))
        }
        _ => Err(type_err("+", a, b).with_verb(verb)),
    }
}

fn sub(a: &Value, b: &Value, verb: &str) -> EvalResult<Value> {
    if let Some(r) = sub_dates(a, b) {
        return r;
    }
    // datetime - relativedelta, rd - rd
    if let Some(r) = super::builtins::try_add_relativedelta(a, b, -1) {
        return r;
    }
    if let Some((x, y)) = both_int(a, b) {
        return x
            .checked_sub(y)
            .map(Value::Int)
            .ok_or_else(|| overflow(x, y, "subtraction"));
    }
    if let Some((x, y)) = numbers(a, b) {
        return Ok(Value::Float(x - y));
    }
    match (a, b) {
        (Value::Array(x), Value::Array(y)) => Ok(Value::Array(
            x.iter()
                .filter(|item| !y.iter().any(|v| v.py_eq(item)))
                .cloned()
                .collect(),
        )),
        (Value::Timedelta(x), Value::Timedelta(y)) => Ok(Value::Timedelta(*x - *y)),
        _ => Err(type_err("-", a, b).with_verb(verb)),
    }
}

fn overflow(x: i64, y: i64, op: &str) -> PyError {
    let _ = y;
    py_error(
        PyExceptionKind::OverflowError,
        format!("integer overflow in {op} ({x} exceeds 64 bits)"),
    )
}

fn mul(a: &Value, b: &Value, verb: &str) -> EvalResult<Value> {
    // str * n / n * str, list * n, tuple * n, timedelta * number
    for (s, n) in [(a, b), (b, a)] {
        if let Value::Str(s) = s {
            if let Some(n) = n.as_i64() {
                if n < 0 {
                    return Ok(Value::Str(String::new()));
                }
                if s.len().saturating_mul(n as usize) > 10_000_000 {
                    return Err(overflow(s.len() as i64, n, "string repetition"));
                }
                return Ok(Value::Str(s.repeat(n as usize)));
            }
        }
        if let Value::Array(items) = s {
            if let Some(n) = n.as_i64() {
                if n <= 0 {
                    return Ok(Value::Array(Vec::new()));
                }
                if items.len().saturating_mul(n as usize) > 10_000_000 {
                    return Err(overflow(items.len() as i64, n, "list repetition"));
                }
                let mut out = Vec::with_capacity(items.len() * n as usize);
                for _ in 0..n {
                    out.extend(items.iter().cloned());
                }
                return Ok(Value::Array(out));
            }
        }
        if let Value::Tuple(items) = s {
            if let Some(n) = n.as_i64() {
                if n <= 0 {
                    return Ok(Value::Tuple(Vec::new()));
                }
                let mut out = Vec::new();
                for _ in 0..n {
                    out.extend(items.iter().cloned());
                }
                return Ok(Value::Tuple(out));
            }
        }
    }
    if let Some(td) = timedelta_of(a) {
        if let Some(n) = b.as_f64() {
            return Ok(Value::Timedelta(TimeDelta::from_micros(
                (td.total_micros() as f64 * n).round() as i64,
            )));
        }
    }
    if let Some(td) = timedelta_of(b) {
        if let Some(n) = a.as_f64() {
            return Ok(Value::Timedelta(TimeDelta::from_micros(
                (td.total_micros() as f64 * n).round() as i64,
            )));
        }
    }
    if let Some((x, y)) = both_int(a, b) {
        return x
            .checked_mul(y)
            .map(Value::Int)
            .ok_or_else(|| overflow(x, y, "multiplication"));
    }
    if let Some((x, y)) = numbers(a, b) {
        return Ok(Value::Float(x * y));
    }
    Err(type_err("*", a, b).with_verb(verb))
}

fn div(a: &Value, b: &Value, verb: &str) -> EvalResult<Value> {
    if let (Some(td), other) = (timedelta_of(a), b) {
        if let Some(td2) = timedelta_of(other) {
            if td2.total_micros() == 0 {
                return Err(zero_div("division by zero"));
            }
            return Ok(Value::Float(td.total_micros() as f64 / td2.total_micros() as f64));
        }
        if let Some(n) = other.as_f64() {
            if n == 0.0 {
                return Err(zero_div("division by zero"));
            }
            return Ok(Value::Timedelta(TimeDelta::from_micros(
                (td.total_micros() as f64 / n).round() as i64,
            )));
        }
    }
    if let Some((x, y)) = numbers(a, b) {
        if y == 0.0 {
            return Err(zero_div("division by zero"));
        }
        return Ok(Value::Float(x / y));
    }
    let _ = verb;
    Err(type_err("/", a, b))
}

fn floordiv(a: &Value, b: &Value, verb: &str) -> EvalResult<Value> {
    if let (Some(td), other) = (timedelta_of(a), b) {
        if let Some(td2) = timedelta_of(other) {
            if td2.total_micros() == 0 {
                return Err(zero_div("integer division or modulo by zero"));
            }
            return Ok(Value::Int(td.total_micros().div_euclid(td2.total_micros())));
        }
    }
    if let Some((x, y)) = both_int(a, b) {
        return Ok(Value::Int(py_floordiv_i64(x, y)?));
    }
    if let Some((x, y)) = numbers(a, b) {
        return Ok(Value::Float(py_floordiv_f64(x, y)?));
    }
    let _ = verb;
    Err(type_err("//", a, b))
}

fn modulo(a: &Value, b: &Value, verb: &str) -> EvalResult<Value> {
    if let Value::Str(fmt) = a {
        return percent_format(fmt, b);
    }
    if let (Some(td), other) = (timedelta_of(a), b) {
        if let Some(td2) = timedelta_of(other) {
            if td2.total_micros() == 0 {
                return Err(zero_div("integer division or modulo by zero"));
            }
            return Ok(Value::Timedelta(TimeDelta::from_micros(
                td.total_micros().rem_euclid(td2.total_micros()),
            )));
        }
    }
    if let Some((x, y)) = both_int(a, b) {
        return Ok(Value::Int(py_mod_i64(x, y)?));
    }
    if let Some((x, y)) = numbers(a, b) {
        return Ok(Value::Float(py_mod_f64(x, y)?));
    }
    let _ = verb;
    Err(type_err("%", a, b))
}

fn shift(a: &Value, b: &Value, left: bool) -> EvalResult<Value> {
    if let Some((x, y)) = both_int(a, b) {
        if y < 0 {
            return Err(py_error(PyExceptionKind::ValueError, "negative shift count"));
        }
        if y > 63 {
            return Err(py_error(
                PyExceptionKind::OverflowError,
                "integer result too large (64-bit)",
            ));
        }
        let r = if left { x.checked_shl(y as u32) } else { x.checked_shr(y as u32) };
        return r.map(Value::Int).ok_or_else(|| overflow(x, y, "shift"));
    }
    Err(type_err(if left { "<<" } else { ">>" }, a, b))
}

fn bit_op(a: &Value, b: &Value, name: &str, f: impl Fn(i64, i64) -> i64) -> EvalResult<Value> {
    if let Some((x, y)) = both_int(a, b) {
        return Ok(Value::Int(f(x, y)));
    }
    Err(type_err(name, a, b))
}

/// `UNARY_OP` (`UNARY_POSITIVE`/`UNARY_NEGATIVE`/`UNARY_NOT`/`UNARY_INVERT`).
pub fn unary_op(op: UnaryOpKind, v: &Value) -> EvalResult<Value> {
    match op {
        UnaryOpKind::Not => Ok(Value::Bool(!v.is_truthy())),
        UnaryOpKind::UAdd => match v {
            Value::Int(_) | Value::Float(_) | Value::Bool(_) => Ok(v.clone()),
            _ => Err(py_error(
                PyExceptionKind::TypeError,
                format!("bad operand type for unary +: '{}'", Value::type_name(v)),
            )),
        },
        UnaryOpKind::USub => match v {
            Value::Int(i) => Ok(Value::Int(i.checked_neg().ok_or_else(|| overflow(*i, 0, "negation"))?)),
            Value::Float(x) => Ok(Value::Float(-x)),
            Value::Bool(b) => Ok(Value::Int(if *b { -1 } else { 0 })),
            _ => Err(py_error(
                PyExceptionKind::TypeError,
                format!("bad operand type for unary -: '{}'", Value::type_name(v)),
            )),
        },
        UnaryOpKind::Invert => match v {
            Value::Int(i) => Ok(Value::Int(!i)),
            Value::Bool(b) => Ok(Value::Int(if *b { -2 } else { -1 })),
            _ => Err(py_error(
                PyExceptionKind::TypeError,
                format!("bad operand type for unary ~: '{}'", Value::type_name(v)),
            )),
        },
    }
}

/// `COMPARE_OP` / `IS_OP` / `CONTAINS_OP` returning a bool.
pub fn compare(op: CmpOpKind, a: &Value, b: &Value) -> EvalResult<bool> {
    use CmpOpKind::*;
    match op {
        Eq => Ok(a.py_eq(b)),
        NotEq => Ok(!a.py_eq(b)),
        Lt | LtE | Gt | GtE => {
            let ord = a.py_cmp(b).ok_or_else(|| {
                py_error(
                    PyExceptionKind::TypeError,
                    format!(
                        "'{}' not supported between instances of '{}' and '{}'",
                        match op {
                            Lt => "<",
                            LtE => "<=",
                            Gt => ">",
                            _ => ">=",
                        },
                        Value::type_name(a),
                        Value::type_name(b)
                    ),
                )
            })?;
            Ok(match op {
                Lt => ord == std::cmp::Ordering::Less,
                LtE => ord != std::cmp::Ordering::Greater,
                Gt => ord == std::cmp::Ordering::Greater,
                _ => ord != std::cmp::Ordering::Less,
            })
        }
        Is => Ok(py_is(a, b)),
        IsNot => Ok(!py_is(a, b)),
        In | NotIn => {
            let contains = contains_value(b, a)?;
            Ok(if op == In { contains } else { !contains })
        }
    }
}

/// `is` identity: `None is None`, same bools, and identical marked objects.
fn py_is(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        _ => {
            if let (Some(x), Some(y)) = (marker(a, M_RANGE), marker(b, M_RANGE)) {
                return x == y;
            }
            false
        }
    }
}

/// `in`: membership (substring, sequence, dict key, range).
fn contains_value(container: &Value, item: &Value) -> EvalResult<bool> {
    // range markers (`5 in range(10)`) are checked arithmetically
    if let Some(r) = marker(container, M_RANGE).and_then(Value::as_slice) {
        let (start, stop, step) = (
            r.first().and_then(Value::as_i64).unwrap_or(0),
            r.get(1).and_then(Value::as_i64).unwrap_or(0),
            r.get(2).and_then(Value::as_i64).unwrap_or(1),
        );
        let i = item.as_i64().ok_or_else(|| {
            py_error(
                PyExceptionKind::TypeError,
                "'in <range>' requires integer as left operand",
            )
        })?;
        if step > 0 {
            return Ok(i >= start && i < stop && (i - start) % step == 0);
        }
        return Ok(i <= start && i > stop && (start - i) % (-step) == 0);
    }
    if marker(container, M_STRUCT_TIME).is_some() {
        let items = marker(container, M_STRUCT_TIME)
            .and_then(Value::as_slice)
            .map(|s| s.to_vec())
            .unwrap_or_default();
        return Ok(items.iter().any(|v| v.py_eq(item)));
    }
    match container {
        Value::Str(s) => match item {
            Value::Str(sub) => Ok(s.contains(sub.as_str())),
            _ => Err(py_error(
                PyExceptionKind::TypeError,
                format!(
                    "'in <string>' requires string as left operand, not {}",
                    Value::type_name(item)
                ),
            )),
        },
        Value::Array(items) | Value::Tuple(items) => Ok(items.iter().any(|v| v.py_eq(item))),
        Value::Object(o) => {
            if super::eval::is_marked(container) {
                return Err(py_error(
                    PyExceptionKind::TypeError,
                    "argument of type is not iterable",
                ));
            }
            let key = dict_key(item)?;
            Ok(o.contains_key(&key))
        }
        Value::Binary(b) => match item {
            Value::Int(i) => Ok(b.contains(&((*i).clamp(0, 255) as u8))),
            Value::Binary(sub) => {
                let needle = sub;
                Ok(b.windows(needle.len().max(1)).any(|w| w == needle))
            }
            _ => Err(py_error(
                PyExceptionKind::TypeError,
                format!(
                    "a bytes-like object is required, not '{}'",
                    Value::type_name(item)
                ),
            )),
        },
        _ => Err(py_error(
            PyExceptionKind::TypeError,
            format!(
                "argument of type '{}' is not iterable",
                Value::type_name(container)
            ),
        )),
    }
}

// ---------------------------------------------------------------------------
// `%` string formatting (`BINARY_MODULO` on str)
// ---------------------------------------------------------------------------

fn percent_format(fmt: &str, value: &Value) -> EvalResult<Value> {
    let args: Vec<Value> = match value {
        Value::Tuple(items) => items.clone(),
        Value::Object(_) => vec![value.clone()],
        one => vec![one.clone()],
    };
    let mut arg_index = 0usize;
    let chars: Vec<char> = fmt.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c != '%' {
            out.push(c);
            i += 1;
            continue;
        }
        i += 1;
        if i >= chars.len() {
            return Err(py_error(
                PyExceptionKind::ValueError,
                "incomplete format",
            ));
        }
        // %(name)s
        if chars[i] == '(' {
            let mut name = String::new();
            i += 1;
            while i < chars.len() && chars[i] != ')' {
                name.push(chars[i]);
                i += 1;
            }
            i += 1; // ')'
            // conversion char
            let conv = chars.get(i).copied().ok_or_else(|| {
                py_error(PyExceptionKind::ValueError, "incomplete format")
            })?;
            i += 1;
            let Value::Object(o) = value else {
                return Err(py_error(
                    PyExceptionKind::TypeError,
                    "format requires a mapping",
                ));
            };
            let v = o.get(&name).cloned().ok_or_else(|| {
                py_error(PyExceptionKind::KeyError, format!("'{name}'"))
            })?;
            push_converted(&mut out, conv, &v, "", 0, false, ' ')?;
            continue;
        }
        // flags/width/precision
        let mut flags = String::new();
        while i < chars.len() && "-+ 0#".contains(chars[i]) {
            flags.push(chars[i]);
            i += 1;
        }
        let mut width = String::new();
        while i < chars.len() && chars[i].is_ascii_digit() {
            width.push(chars[i]);
            i += 1;
        }
        let mut precision = String::new();
        if i < chars.len() && chars[i] == '.' {
            i += 1;
            while i < chars.len() && chars[i].is_ascii_digit() {
                precision.push(chars[i]);
                i += 1;
            }
        }
        let conv = chars.get(i).copied().ok_or_else(|| {
            py_error(PyExceptionKind::ValueError, "incomplete format")
        })?;
        i += 1;
        if conv == '%' {
            out.push('%');
            continue;
        }
        let v = args.get(arg_index).cloned().ok_or_else(|| {
            py_error(
                PyExceptionKind::TypeError,
                "not enough arguments for format string",
            )
        })?;
        arg_index += 1;
        push_converted(
            &mut out,
            conv,
            &v,
            &width,
            precision.parse::<usize>().unwrap_or(usize::MAX),
            flags.contains('0'),
            flags.chars().find(|f| *f == '-' || *f == '+' || *f == ' ').unwrap_or(' '),
        )?;
    }
    if arg_index < args.len() && !matches!(value, Value::Object(_)) {
        return Err(py_error(
            PyExceptionKind::TypeError,
            "not all arguments converted during string formatting",
        ));
    }
    Ok(Value::Str(out))
}

#[allow(clippy::too_many_arguments)]
fn push_converted(
    out: &mut String,
    conv: char,
    v: &Value,
    width: &str,
    precision: usize,
    zero_pad: bool,
    sign_mode: char,
) -> EvalResult<()> {
    let body = match conv {
        's' => v.to_string(),
        'r' => py_repr_of(v),
        'a' => py_repr_of(v),
        'd' | 'i' | 'u' => {
            let n = v.to_i64().ok_or_else(|| {
                py_error(
                    PyExceptionKind::TypeError,
                    format!("%{} format: a number is required, not {}", conv, Value::type_name(v)),
                )
            })?;
            let s = n.abs().to_string();
            let sign = if n < 0 { "-" } else { "" };
            format!("{sign}{s}")
        }
        'f' | 'F' => {
            let x = v.to_f64().ok_or_else(|| {
                py_error(
                    PyExceptionKind::TypeError,
                    format!("must be real number, not {}", Value::type_name(v)),
                )
            })?;
            let prec = if precision == usize::MAX { 6 } else { precision };
            let s = format!("{x:.prec$}");
            if sign_mode == '+' && x >= 0.0 {
                format!("+{s}")
            } else {
                s
            }
        }
        'e' | 'E' => {
            let x = v.to_f64().ok_or_else(|| {
                py_error(
                    PyExceptionKind::TypeError,
                    format!("must be real number, not {}", Value::type_name(v)),
                )
            })?;
            let prec = if precision == usize::MAX { 6 } else { precision };
            let s = format!("{x:.prec$e}");
            // Rust: "1.5e3"; Python: "1.500000e+03"
            let s = fix_exponent(&s);
            if conv == 'E' {
                s.to_uppercase()
            } else {
                s
            }
        }
        'g' | 'G' => {
            let x = v.to_f64().ok_or_else(|| {
                py_error(
                    PyExceptionKind::TypeError,
                    format!("must be real number, not {}", Value::type_name(v)),
                )
            })?;
            odoo::value::py_float_repr(x)
        }
        'x' => {
            let n = v.to_i64().ok_or_else(|| {
                py_error(PyExceptionKind::TypeError, "%x format: an integer is required")
            })?;
            format!("{:x}", n)
        }
        'X' => {
            let n = v.to_i64().ok_or_else(|| {
                py_error(PyExceptionKind::TypeError, "%x format: an integer is required")
            })?;
            format!("{:X}", n)
        }
        'o' => {
            let n = v.to_i64().ok_or_else(|| {
                py_error(PyExceptionKind::TypeError, "%o format: an integer is required")
            })?;
            format!("{:o}", n)
        }
        'c' => match v {
            Value::Str(s) => s.chars().next().map(|c| c.to_string()).unwrap_or_default(),
            Value::Int(i) => char::from_u32(*i as u32)
                .map(|c| c.to_string())
                .ok_or_else(|| py_error(PyExceptionKind::OverflowError, "%c arg not in range(0x110000)"))?,
            _ => {
                return Err(py_error(
                    PyExceptionKind::TypeError,
                    "%c requires an int or a unicode character",
                ))
            }
        },
        _ => {
            return Err(py_error(
                PyExceptionKind::ValueError,
                format!("unsupported format character '{conv}'"),
            ))
        }
    };
    let width: usize = width.parse().unwrap_or(0);
    let pad_char = if zero_pad { '0' } else { ' ' };
    if body.len() < width {
        let pad = pad_char.to_string().repeat(width - body.len());
        // left-align via '-' flag; zero-pad keeps the sign in front
        if sign_mode == '-' {
            out.push_str(&body);
            out.push_str(&pad);
        } else if zero_pad && body.starts_with('-') {
            out.push('-');
            out.push_str(&pad);
            out.push_str(&body[1..]);
        } else {
            out.push_str(&pad);
            out.push_str(&body);
        }
    } else {
        out.push_str(&body);
    }
    Ok(())
}

/// Rust `{:e}` gives `1.5e3`; Python `%e` gives `1.500000e+03`.
fn fix_exponent(s: &str) -> String {
    match s.split_once('e') {
        Some((m, e)) => {
            let (sign, digits) = match e.strip_prefix('-') {
                Some(d) => ("-", d),
                None => ("+", e),
            };
            let digits = if digits.len() < 2 { format!("0{digits}") } else { digits.to_string() };
            format!("{m}e{sign}{digits}")
        }
        None => s.to_string(),
    }
}

// ---------------------------------------------------------------------------
// f-string formatting (FORMAT_VALUE / FORMAT_WITH_SPEC)
// ---------------------------------------------------------------------------

/// One f-string replacement field: conversion + format spec.
pub fn format_value(v: &Value, conversion: Option<char>, spec: Option<&str>) -> EvalResult<String> {
    let converted = match conversion {
        Some('r') => Value::Str(py_repr_of(v)),
        Some('a') => Value::Str(py_repr_of(v)),
        Some('s') => Value::Str(v.to_string()),
        _ => v.clone(),
    };
    match spec {
        None | Some("") => Ok(match &converted {
            Value::Str(s) => s.clone(),
            other => other.to_string(),
        }),
        Some(spec) => format_spec(&converted, spec),
    }
}

/// Python format-spec mini language, common subset:
/// `[[fill]align][sign][z][#][0][width][grouping][.precision][type]`.
fn format_spec(v: &Value, spec: &str) -> EvalResult<String> {
    let chars: Vec<char> = spec.chars().collect();
    let mut i = 0;
    let mut fill = ' ';
    let mut align = '\0';
    if chars.len() >= 2 && matches!(chars[1], '<' | '>' | '^' | '=') {
        fill = chars[0];
        align = chars[1];
        i = 2;
    } else if !chars.is_empty() && matches!(chars[0], '<' | '>' | '^' | '=') {
        align = chars[0];
        i = 1;
    }
    let mut sign = '\0';
    if i < chars.len() && matches!(chars[i], '+' | '-' | ' ') {
        sign = chars[i];
        i += 1;
    }
    if i < chars.len() && chars[i] == '#' {
        i += 1;
    }
    let mut zero = false;
    if i < chars.len() && chars[i] == '0' {
        zero = true;
        i += 1;
    }
    let mut width_str = String::new();
    while i < chars.len() && chars[i].is_ascii_digit() {
        width_str.push(chars[i]);
        i += 1;
    }
    let mut comma = false;
    if i < chars.len() && (chars[i] == ',' || chars[i] == '_') {
        comma = chars[i] == ',';
        i += 1;
    }
    let mut precision: Option<usize> = None;
    if i < chars.len() && chars[i] == '.' {
        i += 1;
        let mut p = String::new();
        while i < chars.len() && chars[i].is_ascii_digit() {
            p.push(chars[i]);
            i += 1;
        }
        precision = Some(p.parse().unwrap_or(6));
    }
    let ty = chars.get(i).copied();
    let width: usize = width_str.parse().unwrap_or(0);
    if align == '\0' && zero {
        align = '=';
    }

    // render the number/body
    let is_num = v.is_number();
    let mut body = match ty {
        None => match v {
            Value::Str(s) => s.clone(),
            other => other.to_string(),
        },
        Some('s') => v.to_string(),
        Some('d') => match v.to_i64() {
            Some(n) => n.abs().to_string(),
            None => {
                return Err(py_error(
                    PyExceptionKind::ValueError,
                    format!("Unknown format code 'd' for object of type '{}'", Value::type_name(v)),
                ))
            }
        },
        Some('f') | Some('F') => {
            let x = num_for_format(v, 'f')?;
            format!("{x:.0$}", precision.unwrap_or(6))
        }
        Some('e') | Some('E') => {
            let x = num_for_format(v, 'e')?;
            fix_exponent(&format!("{x:.e$}", e = precision.unwrap_or(6)))
        }
        Some('g') | Some('G') => {
            let x = num_for_format(v, 'g')?;
            odoo::value::py_float_repr(x)
        }
        Some('x') => format!("{:x}", v.to_i64().unwrap_or(0)),
        Some('X') => format!("{:X}", v.to_i64().unwrap_or(0)),
        Some('o') => format!("{:o}", v.to_i64().unwrap_or(0)),
        Some('b') => format!("{:b}", v.to_i64().unwrap_or(0)),
        Some('%') => {
            let x = num_for_format(v, '%')? * 100.0;
            format!("{x:.0$}%", precision.unwrap_or(6))
        }
        Some('c') => v.to_string(),
        Some(other) => {
            return Err(py_error(
                PyExceptionKind::ValueError,
                format!(
                    "Unknown format code '{other}' for object of type '{}'",
                    Value::type_name(v)
                ),
            ))
        }
    };
    if comma {
        body = group_thousands(&body);
    }
    if let Some(t) = ty {
        if t == 'X' || t == 'E' || t == 'G' || t == 'F' {
            body = body.to_uppercase();
        }
    }
    // sign
    if is_num {
        let neg = body.starts_with('-');
        if !neg && (sign == '+' || sign == ' ') {
            body = format!("{sign}{body}");
        }
    }
    // width / alignment
    if body.chars().count() < width {
        let pad_count = width - body.chars().count();
        let a = if align == '\0' {
            if is_num { '>' } else { '<' }
        } else {
            align
        };
        match a {
            '<' => body.push_str(&fill.to_string().repeat(pad_count)),
            '^' => {
                let left = pad_count / 2;
                let right = pad_count - left;
                body = format!(
                    "{}{}{}",
                    fill.to_string().repeat(left),
                    body,
                    fill.to_string().repeat(right)
                );
            }
            '=' | '>' => {
                if a == '=' && body.starts_with('-') {
                    body = format!(
                        "-{}{}",
                        fill.to_string().repeat(pad_count),
                        &body[1..]
                    );
                } else {
                    body = format!("{}{}", fill.to_string().repeat(pad_count), body);
                }
            }
            _ => body.push_str(&fill.to_string().repeat(pad_count)),
        }
    }
    Ok(body)
}

fn num_for_format(v: &Value, _code: char) -> EvalResult<f64> {
    v.as_f64().ok_or_else(|| {
        py_error(
            PyExceptionKind::TypeError,
            format!(
                "unsupported format string passed to {}.__format__",
                Value::type_name(v)
            ),
        )
    })
}

fn group_thousands(s: &str) -> String {
    let (int_part, frac) = match s.split_once('.') {
        Some((a, b)) => (a, Some(b)),
        None => (s, None),
    };
    let (sign, digits) = match int_part.strip_prefix('-') {
        Some(d) => ("-", d),
        None => ("", int_part),
    };
    let mut grouped = String::new();
    let bytes: Vec<char> = digits.chars().collect();
    for (idx, c) in bytes.iter().enumerate() {
        if idx > 0 && (bytes.len() - idx) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(*c);
    }
    match frac {
        Some(f) => format!("{sign}{grouped}.{f}"),
        None => format!("{sign}{grouped}"),
    }
}

// ---------------------------------------------------------------------------
// date/time helpers shared with builtins.rs
// ---------------------------------------------------------------------------

/// Python `strftime` on a naive datetime/date; the chrono directives mostly
/// match, `%f` (microseconds) becomes `%.6f`.
pub fn strftime_dt(dt: NaiveDateTime, fmt: &str) -> EvalResult<String> {
    let fmt = fmt.replace("%f", "%.6f");
    Ok(dt.format(&fmt).to_string())
}

pub fn strftime_date(d: NaiveDate, fmt: &str) -> EvalResult<String> {
    let fmt = fmt.replace("%f", "%.6f");
    Ok(d.format(&fmt).to_string())
}

/// Python `weekday()`: Monday == 0.
pub fn py_weekday(d: NaiveDate) -> i64 {
    d.weekday().num_days_from_monday() as i64
}

/// The `struct_time` 9-tuple of a datetime.
pub fn struct_time_of(dt: NaiveDateTime) -> Value {
    let date = dt.date();
    marked(
        super::eval::M_STRUCT_TIME,
        Value::Array(vec![
            Value::Int(dt.year() as i64),
            Value::Int(dt.month() as i64),
            Value::Int(dt.day() as i64),
            Value::Int(dt.hour() as i64),
            Value::Int(dt.minute() as i64),
            Value::Int(dt.second() as i64),
            Value::Int(py_weekday(date)),
            Value::Int(date.ordinal() as i64),
            Value::Int(-1),
        ]),
    )
}
