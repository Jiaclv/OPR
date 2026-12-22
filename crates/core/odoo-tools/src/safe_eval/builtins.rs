//! The `safe_eval` builtin whitelist and object surface (unit: tools-c).
//!
//! Ports the `_BUILTINS` whitelist of `evaluation.py`, the wrapped modules it
//! exposes at module level (`datetime`, `dateutil`, `json`, `time` via
//! `wrap_module`), and the attribute/method surface CPython allows on the
//! values that can appear in an evaluation context (dict/str/list/tuple/
//! bytes/date/datetime/timedelta methods, `range`, `time.struct_time`, the
//! minimal `dateutil.relativedelta`). Everything not listed here — `open`,
//! `eval`, `getattr`, `__import__` of anything but the pre-imported modules,
//! dunder anything — is rejected.

use super::eval::{
    dict_key, exception_message, is_marked, marker, marked, EvalResult, Interpreter, M_BUILTIN,
    M_EXCEPTION, M_EXCEPTION_ARGS, M_FUNCTION, M_METHOD, M_MODULE, M_MODULE_REPR, M_RANGE,
    M_RELATIVEDELTA, M_STRUCT_TIME, M_TZ, M_WEEKDAY,
};
use super::ops;
use super::runtime::{py_error, PyError, PyExceptionKind};
use chrono::{
    Datelike, Duration as ChronoDuration, NaiveDate, NaiveDateTime, Offset, TimeZone as _, Timelike,
};
use odoo::prelude::*;

// ---------------------------------------------------------------------------
// Whitelist registry (`_BUILTINS`)
// ---------------------------------------------------------------------------

/// Builtin *functions* of `_BUILTINS` (plus the wrapped-module functions).
const FUNCTIONS: &[&str] = &[
    "abs", "min", "max", "sum", "round", "len", "repr", "sorted", "all", "any", "ord", "chr",
    "divmod", "isinstance", "range", "xrange", "map", "filter", "reduce", "enumerate", "zip",
    "__import__", "json.loads", "json.dumps", "time.time", "time.strptime", "time.strftime",
    "time.sleep", "dateutil.parser.parse", "dateutil.parser.isoparse", "dateutil.tz.gettz",
    // the `math` module is not in the environment (as in Python); these two
    // are only handed out as values (`floor` / `ceil` of the QWeb values)
    "math.floor", "math.ceil",
];

/// `_ALLOWED_MODULES` of evaluation.py: pre-imported so that the mock
/// `__import__` lets them through.
const ALLOWED_IMPORTS: &[&str] = &["_strptime", "math", "time"];

/// Builtin *classes* (callable constructors, usable in `isinstance`).
const CLASSES: &[&str] = &[
    "bytes", "str", "unicode", "bool", "int", "float", "dict", "list", "tuple", "set",
    "Exception", "datetime.date", "datetime.datetime", "datetime.time", "datetime.timedelta",
    "datetime.timezone", "datetime.tzinfo", "dateutil.relativedelta.relativedelta",
    "dateutil.rrule.rrule", "dateutil.rrule.rruleset", "time.struct_time",
];

fn is_class_fq(fq: &str) -> bool {
    CLASSES.contains(&fq)
}

fn short_name(fq: &str) -> &str {
    fq.rsplit('.').next().unwrap_or(fq)
}

/// A builtin value: a marked object carrying its qualified name.
pub fn builtin_value(fq: &str) -> Value {
    marked(M_BUILTIN, Value::Str(fq.to_string()))
}

/// `_BUILTINS`: the name whitelist of a `safe_eval` environment. Each call
/// returns a fresh dict, like `dict(_BUILTINS)` in `safe_eval`.
pub fn builtins() -> Object {
    let mut out = Object::new();
    for fq in FUNCTIONS {
        out.insert((*fq).to_string(), builtin_value(fq));
    }
    for fq in CLASSES {
        out.insert((*fq).to_string(), builtin_value(fq));
    }
    out.insert("__import__".to_string(), builtin_value("__import__"));
    // `True`/`False`/`None` are keywords resolved by the parser; they are in
    // _BUILTINS in the Python source for completeness.
    out.insert("True".to_string(), Value::Bool(true));
    out.insert("False".to_string(), Value::Bool(false));
    out.insert("None".to_string(), Value::Null);
    out
}

/// Name lookup in `_BUILTINS` (the tail of `LOAD_NAME`).
pub fn lookup_builtin(name: &str) -> Option<Value> {
    if FUNCTIONS.contains(&name) || CLASSES.contains(&name) {
        return Some(builtin_value(name));
    }
    match name {
        "True" => Some(Value::Bool(true)),
        "False" => Some(Value::Bool(false)),
        "None" => Some(Value::Null),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

fn type_error(msg: impl Into<String>) -> PyError {
    py_error(PyExceptionKind::TypeError, msg)
}

fn value_error(msg: impl Into<String>) -> PyError {
    py_error(PyExceptionKind::ValueError, msg)
}

fn attribute_error(msg: impl Into<String>) -> PyError {
    py_error(PyExceptionKind::AttributeError, msg)
}

// ---------------------------------------------------------------------------
// Attribute access (`LOAD_ATTR`)
// ---------------------------------------------------------------------------

const DICT_METHODS: &[&str] = &[
    "get", "keys", "values", "items", "update", "pop", "popitem", "setdefault", "clear", "copy",
];
const LIST_METHODS: &[&str] = &[
    "append", "extend", "insert", "remove", "pop", "clear", "index", "count", "sort", "reverse",
    "copy",
];
const TUPLE_METHODS: &[&str] = &["index", "count"];
const STR_METHODS: &[&str] = &[
    "upper", "lower", "title", "capitalize", "casefold", "swapcase", "strip", "lstrip", "rstrip",
    "split", "rsplit", "splitlines", "join", "replace", "startswith", "endswith", "find", "rfind",
    "index", "rindex", "count", "zfill", "center", "ljust", "rjust", "partition", "rpartition",
    "encode", "isdigit", "isalpha", "isalnum", "isspace", "islower", "isupper", "istitle",
    "isnumeric", "isdecimal", "removeprefix", "removesuffix",
];
const SET_METHODS: &[&str] = &[
    "add", "update", "discard", "remove", "clear", "copy", "union", "intersection",
    "difference", "issubset", "issuperset",
];
const BYTES_METHODS: &[&str] = &["decode", "hex", "count", "index", "find"];

/// Methods that mutate their receiver, for the write-back path of `eval.rs`.
pub fn is_mutating_method(attr: &str) -> bool {
    matches!(
        attr,
        "append"
            | "extend"
            | "insert"
            | "remove"
            | "pop"
            | "clear"
            | "sort"
            | "reverse"
            | "update"
            | "setdefault"
            | "add"
            | "discard"
            | "intersection_update"
            | "difference_update"
            | "symmetric_difference_update"
    )
}

/// `LOAD_ATTR` dispatch. Attribute names are already checked for dunders at
/// compile time; this double-checks defensively.
pub fn get_attr(_interp: &mut Interpreter, obj: &Value, attr: &str) -> EvalResult<Value> {
    if attr.contains("__") || super::evaluation::_UNSAFE_ATTRIBUTES.contains(&attr) {
        return Err(py_error(
            PyExceptionKind::NameError,
            format!("Access to forbidden name {attr:?}"),
        ));
    }
    // wrapped module
    if let Some(modname) = marker(obj, M_MODULE).and_then(Value::as_str) {
        return obj
            .as_object()
            .and_then(|o| o.get(attr))
            .cloned()
            .ok_or_else(|| {
                attribute_error(format!("module '{modname}' has no attribute '{attr}'"))
            });
    }
    // builtin class or function
    if let Some(fq) = marker(obj, M_BUILTIN).and_then(Value::as_str) {
        if is_class_fq(fq) && class_has_attr(fq, attr) {
            // class attribute: a static/class method
            return Ok(marked(
                M_METHOD,
                Value::Array(vec![obj.clone(), Value::Str(format!("{fq}.{attr}"))]),
            ));
        }
        return Err(attribute_error(format!(
            "type object '{}' has no attribute '{attr}'",
            short_name(fq)
        )));
    }
    // exception instance
    if let Some(kind) = marker(obj, M_EXCEPTION).and_then(Value::as_str) {
        if attr == "args" {
            let args = marker(obj, M_EXCEPTION_ARGS)
                .and_then(Value::as_slice)
                .map(|a| a.to_vec())
                .unwrap_or_default();
            return Ok(Value::Tuple(args));
        }
        return Err(attribute_error(format!(
            "'{kind}' object has no attribute '{attr}'"
        )));
    }
    // time.struct_time
    if marker(obj, M_STRUCT_TIME).is_some() {
        if let Some(items) = marker(obj, M_STRUCT_TIME).and_then(Value::as_slice) {
            if let Some(idx) = struct_time_attr(attr) {
                return items
                    .get(idx)
                    .cloned()
                    .ok_or_else(|| attribute_error(format!("no attribute '{attr}'")));
            }
        }
        return Err(attribute_error(format!(
            "'struct_time' object has no attribute '{attr}'"
        )));
    }
    // relativedelta instance
    if let Some(rd) = marker(obj, M_RELATIVEDELTA).and_then(Value::as_object) {
        if let Some(v) = rd.get(attr) {
            return Ok(v.clone());
        }
        return Err(attribute_error(format!(
            "'relativedelta' object has no attribute '{attr}'"
        )));
    }
    // plain dict
    if let Some(o) = obj.as_object() {
        if DICT_METHODS.contains(&attr) {
            return Ok(bound_method(obj, &format!("dict.{attr}")));
        }
        let key = attr.to_string();
        return o.get(&key).cloned().ok_or_else(|| {
            attribute_error(format!("'dict' object has no attribute '{attr}'"))
        });
    }
    match obj {
        Value::Str(_) => {
            if STR_METHODS.contains(&attr) {
                Ok(bound_method(obj, &format!("str.{attr}")))
            } else {
                Err(attribute_error(format!(
                    "'str' object has no attribute '{attr}'"
                )))
            }
        }
        Value::Array(_) => {
            if LIST_METHODS.contains(&attr) || SET_METHODS.contains(&attr) {
                Ok(bound_method(obj, &format!("list.{attr}")))
            } else {
                Err(attribute_error(format!(
                    "'list' object has no attribute '{attr}'"
                )))
            }
        }
        Value::Tuple(_) => {
            if TUPLE_METHODS.contains(&attr) {
                Ok(bound_method(obj, &format!("tuple.{attr}")))
            } else {
                Err(attribute_error(format!(
                    "'tuple' object has no attribute '{attr}'"
                )))
            }
        }
        Value::Binary(_) => {
            if BYTES_METHODS.contains(&attr) {
                Ok(bound_method(obj, &format!("bytes.{attr}")))
            } else {
                Err(attribute_error(format!(
                    "'bytes' object has no attribute '{attr}'"
                )))
            }
        }
        Value::Date(d) => date_attr(*d, attr),
        Value::Datetime(dt) => datetime_attr(*dt, attr),
        Value::Timedelta(t) => timedelta_attr(*t, attr),
        _ => Err(attribute_error(format!(
            "'{}' object has no attribute '{attr}'",
            Value::type_name(obj)
        ))),
    }
}

fn bound_method(recv: &Value, id: &str) -> Value {
    marked(
        M_METHOD,
        Value::Array(vec![recv.clone(), Value::Str(id.to_string())]),
    )
}

/// Attributes of a `datetime.date` instance.
fn date_attr(d: NaiveDate, attr: &str) -> EvalResult<Value> {
    match attr {
        "year" => Ok(Value::Int(d.year() as i64)),
        "month" => Ok(Value::Int(d.month() as i64)),
        "day" => Ok(Value::Int(d.day() as i64)),
        _ => {
            if matches!(attr, "strftime" | "replace" | "weekday" | "isoweekday" | "isoformat" | "timetuple") {
                Ok(bound_method(&Value::Date(d), &format!("datetime.date.{attr}")))
            } else {
                Err(attribute_error(format!(
                    "'date' object has no attribute '{attr}'"
                )))
            }
        }
    }
}

/// Attributes of a `datetime.datetime` instance.
fn datetime_attr(dt: NaiveDateTime, attr: &str) -> EvalResult<Value> {
    match attr {
        "year" => Ok(Value::Int(dt.year() as i64)),
        "month" => Ok(Value::Int(dt.month() as i64)),
        "day" => Ok(Value::Int(dt.day() as i64)),
        "hour" => Ok(Value::Int(dt.hour() as i64)),
        "minute" => Ok(Value::Int(dt.minute() as i64)),
        "second" => Ok(Value::Int(dt.second() as i64)),
        "microsecond" => Ok(Value::Int((dt.nanosecond() / 1_000) as i64)),
        _ => {
            if matches!(
                attr,
                "strftime"
                    | "date"
                    | "replace"
                    | "weekday"
                    | "isoweekday"
                    | "isoformat"
                    | "timestamp"
                    | "timetuple"
                    | "astimezone"
            ) {
                Ok(bound_method(&Value::Datetime(dt), &format!("datetime.datetime.{attr}")))
            } else {
                Err(attribute_error(format!(
                    "'datetime' object has no attribute '{attr}'"
                )))
            }
        }
    }
}

/// Attributes of a `datetime.timedelta` instance.
fn timedelta_attr(t: TimeDelta, attr: &str) -> EvalResult<Value> {
    match attr {
        "days" => Ok(Value::Int(t.days())),
        "seconds" => Ok(Value::Int(t.seconds())),
        "microseconds" => Ok(Value::Int(t.microseconds())),
        "total_seconds" => Ok(bound_method(
            &Value::Timedelta(t),
            "datetime.timedelta.total_seconds",
        )),
        _ => Err(attribute_error(format!(
            "'timedelta' object has no attribute '{attr}'"
        ))),
    }
}

fn struct_time_attr(attr: &str) -> Option<usize> {
    Some(match attr {
        "tm_year" => 0,
        "tm_mon" => 1,
        "tm_mday" => 2,
        "tm_hour" => 3,
        "tm_min" => 4,
        "tm_sec" => 5,
        "tm_wday" => 6,
        "tm_yday" => 7,
        "tm_isdst" => 8,
        _ => return None,
    })
}

/// Static attributes of builtin classes (`datetime.datetime.now` etc.).
fn class_has_attr(fq: &str, attr: &str) -> bool {
    match fq {
        "datetime.datetime" => matches!(
            attr,
            "now" | "today" | "utcnow" | "fromtimestamp" | "utcfromtimestamp" | "strptime"
                | "combine"
        ),
        "datetime.date" => matches!(
            attr,
            "today" | "fromtimestamp" | "fromordinal" | "fromisoformat"
        ),
        "datetime.timezone" => attr == "utc",
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// Calls
// ---------------------------------------------------------------------------

/// `CALL` dispatch for builtin values.
pub fn call_builtin(
    interp: &mut Interpreter,
    fq: &str,
    args: &[Value],
    kwargs: &Object,
) -> EvalResult<Value> {
    match fq {
        "len" => builtin_len(args),
        "repr" => Ok(Value::Str(py_repr_of(arg(args, 0, "repr")?))),
        "abs" => builtin_abs(args),
        "min" | "max" => builtin_min_max(interp, fq, args, kwargs),
        "sum" => builtin_sum(interp, args, kwargs),
        "round" => builtin_round(args),
        "sorted" => builtin_sorted(interp, args, kwargs),
        "all" => builtin_all_any(args, true),
        "any" => builtin_all_any(args, false),
        "ord" => builtin_ord(args),
        "chr" => builtin_chr(args),
        "divmod" => builtin_divmod(args),
        "isinstance" => builtin_isinstance(args),
        "range" | "xrange" => builtin_range(args),
        "map" => builtin_map(interp, args),
        "filter" => builtin_filter(interp, args),
        "reduce" => builtin_reduce(interp, args),
        "enumerate" => builtin_enumerate(args),
        "zip" => builtin_zip(args),
        "__import__" => {
            // `_import` of evaluation.py: returns None; raises only when the
            // module is not already in `sys.modules` (the _ALLOWED_MODULES
            // are imported at module load).
            let name = arg(args, 0, "__import__")?
                .as_str()
                .unwrap_or("")
                .to_string();
            if ALLOWED_IMPORTS.contains(&name.as_str()) {
                Ok(Value::Null)
            } else {
                Err(py_error(
                    PyExceptionKind::ImportError,
                    format!("module {name} should be imported before calling safe_eval()"),
                ))
            }
        }
        "math.floor" | "math.ceil" => math_floor_ceil(fq, args),
        // constructors
        "str" | "unicode" => builtin_str(args),
        "int" => builtin_int(args, kwargs),
        "float" => builtin_float(args),
        "bool" => Ok(Value::Bool(arg(args, 0, "bool").map(|v| v.is_truthy()).unwrap_or(false))),
        "bytes" => builtin_bytes(args),
        "list" => builtin_list(args),
        "tuple" => builtin_tuple(args),
        "dict" => builtin_dict(args, kwargs),
        "set" => builtin_set(args),
        "Exception" => {
            let mut o = Object::new();
            o.insert(M_EXCEPTION.to_string(), Value::Str("Exception".to_string()));
            o.insert(M_EXCEPTION_ARGS.to_string(), Value::Array(args.to_vec()));
            Ok(Value::Object(o))
        }
        "time.struct_time" => builtin_struct_time(args),
        "datetime.date" => datetime_date_construct(args),
        "datetime.datetime" => datetime_datetime_construct(args, kwargs),
        "datetime.timedelta" => datetime_timedelta_construct(args, kwargs),
        "datetime.time" | "datetime.tzinfo" => Err(type_error(
            "aware time values are not supported in the Rust safe_eval (naive datetimes only)",
        )),
        "datetime.timezone" => Err(type_error(
            "timezone objects are not supported in the Rust safe_eval (naive datetimes only)",
        )),
        "dateutil.relativedelta.relativedelta" => relativedelta_construct(args, kwargs),
        "dateutil.rrule.rrule" | "dateutil.rrule.rruleset" => Err(py_error(
            PyExceptionKind::RuntimeError,
            "dateutil.rrule is not supported in the Rust safe_eval",
        )),
        "json.loads" => json_loads(args),
        "json.dumps" => json_dumps(args),
        "time.time" => Ok(Value::Float(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs_f64())
                .unwrap_or(0.0),
        )),
        "time.sleep" => {
            let secs = arg(args, 0, "sleep")?.as_f64().unwrap_or(0.0);
            std::thread::sleep(std::time::Duration::from_secs_f64(secs.max(0.0)));
            Ok(Value::Null)
        }
        "time.strptime" => time_strptime(args),
        "time.strftime" => time_strftime(args),
        "dateutil.parser.parse" => dateutil_parse(arg(args, 0, "parse")?, false),
        "dateutil.parser.isoparse" => dateutil_parse(arg(args, 0, "isoparse")?, true),
        "dateutil.tz.gettz" => {
            let name = arg(args, 0, "gettz")?
                .as_str()
                .unwrap_or("")
                .to_string();
            // the patched zoneinfo resolves legacy tz names
            if crate::_monkeypatches::zoneinfo::resolve_timezone(&name).is_some() {
                Ok(marked(M_TZ, Value::Str(name)))
            } else {
                // Python's gettz returns None for unknown zones
                Ok(Value::Null)
            }
        }
        _ => Err(type_error(format!("'{fq}' is not callable"))),
    }
}

fn arg<'a>(args: &'a [Value], i: usize, who: &str) -> EvalResult<&'a Value> {
    args.get(i)
        .ok_or_else(|| type_error(format!("{who} expected at least {} argument(s)", i + 1)))
}

fn kw<'a>(kwargs: &'a Object, key: &str) -> Option<&'a Value> {
    kwargs.get(key)
}

// -- simple functions --------------------------------------------------------

fn builtin_len(args: &[Value]) -> EvalResult<Value> {
    let v = arg(args, 0, "len")?;
    match v.len() {
        Some(n) => Ok(Value::Int(n as i64)),
        None => Err(type_error(format!(
            "object of type '{}' has no len()",
            Value::type_name(v)
        ))),
    }
}

fn builtin_abs(args: &[Value]) -> EvalResult<Value> {
    let v = arg(args, 0, "abs")?;
    match v {
        Value::Int(i) => Ok(Value::Int(i.abs())),
        Value::Float(x) => Ok(Value::Float(x.abs())),
        Value::Bool(b) => Ok(Value::Int(*b as i64)),
        Value::Timedelta(t) => Ok(Value::Timedelta(if t.total_micros() < 0 { -*t } else { *t })),
        _ => Err(type_error(format!(
            "bad operand type for abs(): '{}'",
            Value::type_name(v)
        ))),
    }
}

/// `math.floor` / `math.ceil`: Python's C functions (int in, int out; a float
/// is rounded; NaN and infinity raise like CPython).
fn math_floor_ceil(fq: &str, args: &[Value]) -> EvalResult<Value> {
    let v = arg(args, 0, &fq[5..])?;
    let x = match v {
        Value::Int(i) => return Ok(Value::Int(*i)),
        Value::Bool(b) => return Ok(Value::Int(*b as i64)),
        Value::Float(x) => *x,
        _ => {
            return Err(type_error(format!(
                "must be real number, not {}",
                Value::type_name(v)
            )))
        }
    };
    if x.is_nan() {
        return Err(value_error("cannot convert float NaN to integer"));
    }
    if !x.is_finite() {
        return Err(py_error(
            PyExceptionKind::OverflowError,
            "cannot convert float infinity to integer",
        ));
    }
    let n = if fq == "math.floor" { x.floor() } else { x.ceil() };
    Ok(Value::Int(n as i64))
}

fn builtin_min_max(
    interp: &mut Interpreter,
    which: &str,
    args: &[Value],
    kwargs: &Object,
) -> EvalResult<Value> {
    let key = kw(kwargs, "key");
    let default = kw(kwargs, "default").cloned();
    let items: Vec<Value> = if args.len() == 1 {
        let mut it = get_iter(&args[0])?;
        let mut out = Vec::new();
        while let Some(v) = it.next() {
            out.push(v);
        }
        out
    } else {
        args.to_vec()
    };
    if items.is_empty() {
        return match default {
            Some(d) => Ok(d),
            None => Err(value_error(format!("{which}() arg is an empty sequence"))),
        };
    }
    let mut best = items[0].clone();
    let mut best_key = match key {
        Some(k) => interp.call_value(k, &[best.clone()], &Object::new())?,
        None => best.clone(),
    };
    for item in &items[1..] {
        let item_key = match key {
            Some(k) => interp.call_value(k, &[item.clone()], &Object::new())?,
            None => item.clone(),
        };
        let ord = item_key.py_cmp(&best_key).ok_or_else(|| {
            type_error(format!(
                "'<' not supported between instances of '{}' and '{}'",
                Value::type_name(&item_key),
                Value::type_name(&best_key)
            ))
        })?;
        let better = if which == "min" {
            ord == std::cmp::Ordering::Less
        } else {
            ord == std::cmp::Ordering::Greater
        };
        if better {
            best = item.clone();
            best_key = item_key;
        }
    }
    Ok(best)
}

fn builtin_sum(interp: &mut Interpreter, args: &[Value], kwargs: &Object) -> EvalResult<Value> {
    let start = match args.get(1).or_else(|| kw(kwargs, "start")) {
        Some(v) => v.clone(),
        None => Value::Int(0),
    };
    let mut it = get_iter(arg(args, 0, "sum")?)?;
    let mut acc = start.clone();
    if matches!(acc, Value::Str(_)) {
        return Err(type_error(
            "sum() can't sum strings [use ''.join(seq) instead]",
        ));
    }
    while let Some(v) = it.next() {
        acc = super::ops::bin_op(super::ast::BinOpKind::Add, &acc, &v, false)?;
    }
    let _ = interp;
    Ok(acc)
}

fn builtin_round(args: &[Value]) -> EvalResult<Value> {
    let v = arg(args, 0, "round")?;
    let ndigits = args.get(1).and_then(Value::as_i64);
    match (v, ndigits) {
        (Value::Int(i), None) => Ok(Value::Int(*i)),
        (Value::Int(i), Some(_)) => Ok(Value::Int(*i)),
        (Value::Bool(b), None) => Ok(Value::Int(*b as i64)),
        (Value::Bool(b), Some(_)) => Ok(Value::Int(*b as i64)),
        (Value::Float(x), None) => Ok(Value::Int(x.round_ties_even() as i64)),
        (Value::Float(x), Some(n)) => {
            let factor = 10f64.powi(n.clamp(-300, 300) as i32);
            Ok(Value::Float((x * factor).round_ties_even() / factor))
        }
        _ => Err(type_error(format!(
            "type {} doesn't define __round__ method",
            Value::type_name(v)
        ))),
    }
}

fn builtin_sorted(
    interp: &mut Interpreter,
    args: &[Value],
    kwargs: &Object,
) -> EvalResult<Value> {
    let mut items = {
        let mut it = get_iter(arg(args, 0, "sorted")?)?;
        let mut out = Vec::new();
        while let Some(v) = it.next() {
            out.push(v);
        }
        out
    };
    let key = kw(kwargs, "key").cloned();
    let reverse = kw(kwargs, "reverse").map(Value::is_truthy).unwrap_or(false);
    let mut keyed: Vec<(Value, Value)> = Vec::with_capacity(items.len());
    for item in items {
        let k = match &key {
            Some(k) => interp.call_value(k, &[item.clone()], &Object::new())?,
            None => item.clone(),
        };
        keyed.push((k, item));
    }
    keyed.sort_by(|a, b| {
        a.0.py_cmp(&b.0)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    if reverse {
        keyed.reverse();
    }
    items = keyed.into_iter().map(|(_, v)| v).collect();
    Ok(Value::Array(items))
}

fn builtin_all_any(args: &[Value], all: bool) -> EvalResult<Value> {
    let mut it = get_iter(arg(args, 0, if all { "all" } else { "any" })?)?;
    while let Some(v) = it.next() {
        if all && !v.is_truthy() {
            return Ok(Value::Bool(false));
        }
        if !all && v.is_truthy() {
            return Ok(Value::Bool(true));
        }
    }
    Ok(Value::Bool(all))
}

fn builtin_ord(args: &[Value]) -> EvalResult<Value> {
    let v = arg(args, 0, "ord")?;
    match v {
        Value::Str(s) => {
            let mut chars = s.chars();
            let c = chars.next().ok_or_else(|| {
                type_error("ord() string expected at least 1 character")
            })?;
            if chars.next().is_some() {
                return Err(type_error("ord() expected a character"));
            }
            Ok(Value::Int(c as u32 as i64))
        }
        _ => Err(type_error(format!(
            "ord() expected string, not {}",
            Value::type_name(v)
        ))),
    }
}

fn builtin_chr(args: &[Value]) -> EvalResult<Value> {
    let v = arg(args, 0, "chr")?;
    let i = v.as_i64().ok_or_else(|| {
        type_error("an integer is required for chr()".to_string())
    })?;
    char::from_u32(i as u32)
        .map(|c| Value::Str(c.to_string()))
        .ok_or_else(|| value_error(format!("{i} is not a valid unicode code point")))
}

fn builtin_divmod(args: &[Value]) -> EvalResult<Value> {
    let a = arg(args, 0, "divmod")?;
    let b = arg(args, 1, "divmod")?;
    let q = super::ops::bin_op(super::ast::BinOpKind::FloorDiv, a, b, false)?;
    let r = super::ops::bin_op(super::ast::BinOpKind::Mod, a, b, false)?;
    Ok(Value::Tuple(vec![q, r]))
}

fn builtin_isinstance(args: &[Value]) -> EvalResult<Value> {
    let v = arg(args, 0, "isinstance")?;
    let classes = arg(args, 1, "isinstance")?;
    let classes = match classes.as_slice() {
        Some(items) => items.to_vec(),
        None => vec![classes.clone()],
    };
    for c in &classes {
        let fq = marker(c, M_BUILTIN).and_then(Value::as_str);
        let Some(fq) = fq else {
            return Err(type_error(
                "isinstance() arg 2 must be a type, tuple of types or an all()",
            ));
        };
        if value_is_instance_of(v, fq) {
            return Ok(Value::Bool(true));
        }
    }
    Ok(Value::Bool(false))
}

fn value_is_instance_of(v: &Value, fq: &str) -> bool {
    match fq {
        "str" | "unicode" => matches!(v, Value::Str(_)),
        "bytes" => matches!(v, Value::Binary(_)),
        "int" => matches!(v, Value::Int(_) | Value::Bool(_)),
        "float" => matches!(v, Value::Float(_)),
        "bool" => matches!(v, Value::Bool(_)),
        "list" | "set" => matches!(v, Value::Array(a) if !has_set_marker(a)),
        "tuple" => matches!(v, Value::Tuple(_)),
        "dict" => matches!(v, Value::Object(o) if !is_marked(v)) && marker(v, M_BUILTIN).is_none(),
        "Exception" => marker(v, M_EXCEPTION).is_some(),
        "datetime.datetime" => matches!(v, Value::Datetime(_)),
        "datetime.date" => matches!(v, Value::Date(_) | Value::Datetime(_)),
        "datetime.timedelta" => matches!(v, Value::Timedelta(_)),
        "time.struct_time" => marker(v, M_STRUCT_TIME).is_some(),
        "dateutil.relativedelta.relativedelta" => marker(v, M_RELATIVEDELTA).is_some(),
        _ => false,
    }
}

fn has_set_marker(_: &[Value]) -> bool {
    // sets and lists share the Array representation (documented deviation)
    false
}

// -- range -------------------------------------------------------------------

fn builtin_range(args: &[Value]) -> EvalResult<Value> {
    let as_int = |v: &Value| -> EvalResult<i64> {
        v.as_i64().ok_or_else(|| {
            type_error(format!(
                "'{}' object cannot be interpreted as an integer",
                Value::type_name(v)
            ))
        })
    };
    let (start, stop, step) = match args.len() {
        0 => return Err(type_error("range expected at least 1 argument, got 0")),
        1 => (0, as_int(&args[0])?, 1),
        2 => (as_int(&args[0])?, as_int(&args[1])?, 1),
        _ => (as_int(&args[0])?, as_int(&args[1])?, as_int(&args[2])?),
    };
    if step == 0 {
        return Err(value_error("range() arg 3 must not be zero"));
    }
    Ok(marked(
        M_RANGE,
        Value::Array(vec![Value::Int(start), Value::Int(stop), Value::Int(step)]),
    ))
}

pub fn range_len(start: i64, stop: i64, step: i64) -> i64 {
    if step > 0 {
        ((stop - start).max(0) + step - 1).max(0) / step
    } else {
        ((start - stop).max(0) - step - 1).max(0) / (-step)
    }
}

// -- eager iteration builtins ------------------------------------------------

fn builtin_map(interp: &mut Interpreter, args: &[Value]) -> EvalResult<Value> {
    if args.len() < 2 {
        return Err(type_error("map() must have at least two arguments."));
    }
    let func = args[0].clone();
    let mut iters: Vec<PyIter> = args[1..]
        .iter()
        .map(get_iter)
        .collect::<EvalResult<_>>()?;
    let mut out = Vec::new();
    loop {
        let mut items = Vec::with_capacity(iters.len());
        for it in iters.iter_mut() {
            match it.next() {
                Some(v) => items.push(v),
                None => return Ok(Value::Array(out)),
            }
        }
        let v = interp.call_value(&func, &items, &Object::new())?;
        out.push(v);
    }
}

fn builtin_filter(interp: &mut Interpreter, args: &[Value]) -> EvalResult<Value> {
    let func = arg(args, 0, "filter")?;
    let mut it = get_iter(arg(args, 1, "filter")?)?;
    let mut out = Vec::new();
    while let Some(v) = it.next() {
        let keep = if matches!(func, Value::Null) {
            v.is_truthy()
        } else {
            interp.call_value(func, &[v.clone()], &Object::new())?.is_truthy()
        };
        if keep {
            out.push(v);
        }
    }
    Ok(Value::Array(out))
}

fn builtin_reduce(interp: &mut Interpreter, args: &[Value]) -> EvalResult<Value> {
    let func = arg(args, 0, "reduce")?.clone();
    let mut it = get_iter(arg(args, 1, "reduce")?)?;
    let mut acc = match args.get(2) {
        Some(init) => init.clone(),
        None => match it.next() {
            Some(v) => v,
            None => {
                return Err(type_error(
                    "reduce() of empty iterable with no initial value",
                ))
            }
        },
    };
    while let Some(v) = it.next() {
        acc = interp.call_value(&func, &[acc, v], &Object::new())?;
    }
    Ok(acc)
}

fn builtin_enumerate(args: &[Value]) -> EvalResult<Value> {
    let start = args.get(1).and_then(Value::as_i64).unwrap_or(0);
    let mut it = get_iter(arg(args, 0, "enumerate")?)?;
    let mut out = Vec::new();
    let mut i = start;
    while let Some(v) = it.next() {
        out.push(Value::Tuple(vec![Value::Int(i), v]));
        i += 1;
    }
    Ok(Value::Array(out))
}

fn builtin_zip(args: &[Value]) -> EvalResult<Value> {
    let mut iters: Vec<PyIter> = args.iter().map(get_iter).collect::<EvalResult<_>>()?;
    let mut out = Vec::new();
    'outer: loop {
        let mut items = Vec::with_capacity(iters.len());
        for it in iters.iter_mut() {
            match it.next() {
                Some(v) => items.push(v),
                None => break 'outer,
            }
        }
        out.push(Value::Tuple(items));
    }
    Ok(Value::Array(out))
}

// -- constructors ------------------------------------------------------------

fn builtin_str(args: &[Value]) -> EvalResult<Value> {
    Ok(Value::Str(match arg(args, 0, "str") {
        Ok(v) => py_str_of(v),
        Err(_) => String::new(),
    }))
}

fn builtin_int(args: &[Value], kwargs: &Object) -> EvalResult<Value> {
    if args.is_empty() {
        return Ok(Value::Int(0));
    }
    let v = &args[0];
    let base = match args.get(1).or_else(|| kw(kwargs, "base")) {
        Some(b) => b.as_i64().unwrap_or(10),
        None => 0,
    };
    match v {
        Value::Int(i) => {
            if base != 0 && base != 10 {
                return Err(type_error(
                    "int() can't convert non-string with explicit base",
                ));
            }
            Ok(Value::Int(*i))
        }
        Value::Bool(b) => Ok(Value::Int(*b as i64)),
        Value::Float(x) => Ok(Value::Int(x.trunc() as i64)),
        Value::Str(s) => {
            let trimmed = s.trim();
            let parsed = if base == 0 {
                if let Some(rest) = trimmed
                    .strip_prefix("0x")
                    .or_else(|| trimmed.strip_prefix("0X"))
                {
                    i64::from_str_radix(rest, 16)
                } else if let Some(rest) = trimmed
                    .strip_prefix("0o")
                    .or_else(|| trimmed.strip_prefix("0O"))
                {
                    i64::from_str_radix(rest, 8)
                } else if let Some(rest) = trimmed
                    .strip_prefix("0b")
                    .or_else(|| trimmed.strip_prefix("0B"))
                {
                    i64::from_str_radix(rest, 2)
                } else {
                    trimmed.parse::<i64>()
                }
            } else if base == 10 {
                trimmed.parse::<i64>()
            } else {
                let radix_trim = trimmed
                    .strip_prefix("0x")
                    .or_else(|| trimmed.strip_prefix("0X"))
                    .or_else(|| trimmed.strip_prefix("0o"))
                    .or_else(|| trimmed.strip_prefix("0O"))
                    .or_else(|| trimmed.strip_prefix("0b"))
                    .or_else(|| trimmed.strip_prefix("0B"))
                    .unwrap_or(trimmed);
                i64::from_str_radix(radix_trim, base.clamp(2, 36) as u32)
            };
            parsed.map(Value::Int).map_err(|_| {
                value_error(format!(
                    "invalid literal for int() with base {}: '{trimmed}'",
                    if base == 0 { 10 } else { base }
                ))
            })
        }
        _ => Err(type_error(format!(
            "int() argument must be a string, a bytes-like object or a real number, not '{}'",
            Value::type_name(v)
        ))),
    }
}

fn builtin_float(args: &[Value]) -> EvalResult<Value> {
    let v = match args.first() {
        Some(v) => v,
        None => return Ok(Value::Float(0.0)),
    };
    match v {
        Value::Float(x) => Ok(Value::Float(*x)),
        Value::Int(i) => Ok(Value::Float(*i as f64)),
        Value::Bool(b) => Ok(Value::Float(if *b { 1.0 } else { 0.0 })),
        Value::Str(s) => s.trim().parse::<f64>().map(Value::Float).map_err(|_| {
            value_error(format!("could not convert string to float: '{s}'"))
        }),
        _ => Err(type_error(format!(
            "float() argument must be a string or a real number, not '{}'",
            Value::type_name(v)
        ))),
    }
}

fn builtin_bytes(args: &[Value]) -> EvalResult<Value> {
    if args.is_empty() {
        return Ok(Value::Binary(Vec::new()));
    }
    match &args[0] {
        Value::Str(s) => Ok(Value::Binary(s.as_bytes().to_vec())),
        Value::Binary(b) => Ok(Value::Binary(b.clone())),
        Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let i = item.as_i64().unwrap_or(-1);
                if !(0..=255).contains(&i) {
                    return Err(value_error("bytes must be in range(0, 256)"));
                }
                out.push(i as u8);
            }
            Ok(Value::Binary(out))
        }
        Value::Int(n) => Ok(Value::Binary(vec![0u8; (*n).clamp(0, 10_000_000) as usize])),
        _ => Err(type_error(format!(
            "cannot convert '{}' to bytes",
            Value::type_name(&args[0])
        ))),
    }
}

fn builtin_list(args: &[Value]) -> EvalResult<Value> {
    match args.first() {
        None => Ok(Value::Array(Vec::new())),
        Some(v) => {
            let mut it = get_iter(v)?;
            let mut out = Vec::new();
            while let Some(x) = it.next() {
                out.push(x);
            }
            Ok(Value::Array(out))
        }
    }
}

fn builtin_tuple(args: &[Value]) -> EvalResult<Value> {
    match args.first() {
        None => Ok(Value::Tuple(Vec::new())),
        Some(v) => {
            let mut it = get_iter(v)?;
            let mut out = Vec::new();
            while let Some(x) = it.next() {
                out.push(x);
            }
            Ok(Value::Tuple(out))
        }
    }
}

fn builtin_dict(args: &[Value], kwargs: &Object) -> EvalResult<Value> {
    let mut out = Object::new();
    if let Some(v) = args.first() {
        match v {
            Value::Object(o) => {
                for (k, val) in o {
                    out.insert(k.clone(), val.clone());
                }
            }
            other => {
                let mut it = get_iter(other)?;
                while let Some(item) = it.next() {
                    let pair = item.as_slice().ok_or_else(|| {
                        type_error(format!(
                            "cannot convert dictionary update sequence element #0 to a sequence"
                        ))
                    })?;
                    if pair.len() != 2 {
                        return Err(value_error(
                            "dictionary update sequence element has length != 2",
                        ));
                    }
                    out.insert(dict_key(&pair[0])?, pair[1].clone());
                }
            }
        }
    }
    for (k, v) in kwargs {
        out.insert(k.clone(), v.clone());
    }
    Ok(Value::Object(out))
}

fn builtin_set(args: &[Value]) -> EvalResult<Value> {
    let mut out: Vec<Value> = Vec::new();
    if let Some(v) = args.first() {
        let mut it = get_iter(v)?;
        while let Some(x) = it.next() {
            if !out.iter().any(|e| e.py_eq(&x)) {
                out.push(x);
            }
        }
    }
    Ok(Value::Array(out))
}

fn builtin_struct_time(args: &[Value]) -> EvalResult<Value> {
    let seq = arg(args, 0, "struct_time")?
        .as_slice()
        .ok_or_else(|| type_error("struct_time() argument must be a sequence"))?
        .to_vec();
    if seq.len() != 9 {
        return Err(type_error("time.struct_time() takes a 9-sequence"));
    }
    Ok(marked(M_STRUCT_TIME, Value::Array(seq)))
}

// -- datetime constructors ---------------------------------------------------

fn local_now() -> NaiveDateTime {
    chrono::Local::now().naive_local()
}

fn today_date() -> NaiveDate {
    chrono::Local::now().date_naive()
}

fn datetime_date_construct(args: &[Value]) -> EvalResult<Value> {
    let y = arg(args, 0, "date")?.as_i64().unwrap_or(1);
    let m = arg(args, 1, "date")?.as_i64().unwrap_or(1);
    let d = arg(args, 2, "date")?.as_i64().unwrap_or(1);
    NaiveDate::from_ymd_opt(y as i32, m as u32, d as u32)
        .map(Value::Date)
        .ok_or_else(|| value_error(format!("invalid date {y}-{m}-{d}")))
}

#[allow(clippy::too_many_arguments)]
fn datetime_datetime_construct(args: &[Value], kwargs: &Object) -> EvalResult<Value> {
    let get = |name: &str, i: usize, default: i64| -> EvalResult<i64> {
        if let Some(v) = args.get(i) {
            return v
                .as_i64()
                .ok_or_else(|| type_error(format!("an integer is required for {name}")));
        }
        if let Some(v) = kw(kwargs, name) {
            return v
                .as_i64()
                .ok_or_else(|| type_error(format!("an integer is required for {name}")));
        }
        Ok(default)
    };
    let y = get("year", 0, 1)?;
    let m = get("month", 1, 1)?;
    let d = get("day", 2, 1)?;
    let h = get("hour", 3, 0)?;
    let mi = get("minute", 4, 0)?;
    let s = get("second", 5, 0)?;
    let us = get("microsecond", 6, 0)?;
    let date = NaiveDate::from_ymd_opt(y as i32, m as u32, d as u32)
        .ok_or_else(|| value_error(format!("invalid datetime {y}-{m}-{d}")))?;
    let time = chrono::NaiveTime::from_hms_micro_opt(h as u32, mi as u32, s as u32, us as u32)
        .ok_or_else(|| value_error(format!("invalid time {h}:{mi}:{s}.{us}")))?;
    Ok(Value::Datetime(NaiveDateTime::new(date, time)))
}

fn datetime_timedelta_construct(args: &[Value], kwargs: &Object) -> EvalResult<Value> {
    let get = |name: &str, i: usize| -> f64 {
        if let Some(v) = args.get(i) {
            return v.as_f64().unwrap_or(0.0);
        }
        kw(kwargs, name).and_then(Value::as_f64).unwrap_or(0.0)
    };
    let weeks = get("weeks", 3);
    let days = get("days", 0);
    let hours = get("hours", 4);
    let minutes = get("minutes", 5);
    let seconds = get("seconds", 1);
    let milliseconds = get("milliseconds", 6);
    let microseconds = get("microseconds", 2);
    let total = weeks * 604_800_000_000.0
        + days * 86_400_000_000.0
        + hours * 3_600_000_000.0
        + minutes * 60_000_000.0
        + seconds * 1_000_000.0
        + milliseconds * 1_000.0
        + microseconds;
    Ok(Value::Timedelta(TimeDelta::from_micros(total.round() as i64)))
}

// -- dateutil ----------------------------------------------------------------

const WEEKDAY_NAMES: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];

pub fn weekday_value(idx: usize) -> Value {
    marked(M_WEEKDAY, Value::Int(idx as i64))
}

/// `relativedelta(...)` value: a marked object with the relative fields.
fn relativedelta_construct(args: &[Value], kwargs: &Object) -> EvalResult<Value> {
    if !args.is_empty() {
        return Err(type_error(
            "relativedelta(dt1, dt2) differences are not supported in the Rust safe_eval",
        ));
    }
    let mut fields = Object::new();
    for name in [
        "years",
        "months",
        "days",
        "leapdays",
        "weeks",
        "hours",
        "minutes",
        "seconds",
        "microseconds",
    ] {
        let v = kw(kwargs, name).and_then(Value::as_f64).unwrap_or(0.0);
        fields.insert(name.to_string(), Value::Int(v as i64));
    }
    let mut weekday = -1i64;
    let mut weekday_n = 0i64;
    if let Some(w) = kw(kwargs, "weekday") {
        if let Some(items) = marker(w, M_WEEKDAY).and_then(Value::as_slice) {
            weekday = items.first().and_then(Value::as_i64).unwrap_or(-1);
            weekday_n = items.get(1).and_then(Value::as_i64).unwrap_or(0);
        } else if let Some(i) = w.as_i64() {
            weekday = i;
        }
    }
    fields.insert("weekday".to_string(), Value::Int(weekday));
    fields.insert("weekday_n".to_string(), Value::Int(weekday_n));
    Ok(marked(M_RELATIVEDELTA, Value::Object(fields)))
}

/// Apply a relativedelta to a datetime/date (`dt + relativedelta(...)`).
pub fn apply_relativedelta(base: NaiveDateTime, rd: &Object, sign: i64) -> EvalResult<Value> {    let f = |name: &str| -> i64 { rd.get(name).and_then(Value::as_i64).unwrap_or(0) * sign };
    let mut date = base.date();
    // months (with day clamping like dateutil)
    let total_months = f("years") * 12 + f("months");
    if total_months != 0 {
        let mut y = date.year() as i64 + total_months / 12;
        let mut m = date.month() as i64 + (total_months % 12);
        if m > 12 {
            y += 1;
            m -= 12;
        }
        if m < 1 {
            y -= 1;
            m += 12;
        }
        let day = date.day().min(days_in_month(y, m) as u32);
        date = NaiveDate::from_ymd_opt(y as i32, m as u32, day)
            .ok_or_else(|| value_error("invalid month arithmetic"))?;
    }
    // days + weeks
    let total_days = f("weeks") * 7 + f("days");
    if total_days != 0 {
        date = date
            .checked_add_signed(ChronoDuration::days(total_days))
            .ok_or_else(|| value_error("date out of range"))?;
    }
    // weekday jump (approximation of dateutil: only when no day offset)
    let weekday = rd.get("weekday").and_then(Value::as_i64).unwrap_or(-1);
    let weekday_n = rd.get("weekday_n").and_then(Value::as_i64).unwrap_or(0);
    if weekday >= 0 && f("days") == 0 && f("weeks") == 0 {
        let cur = ops::py_weekday(date);
        if cur != weekday {
            let jump = if sign > 0 {
                (weekday - cur).rem_euclid(7)
            } else {
                -((cur - weekday).rem_euclid(7))
            };
            date = date
                .checked_add_signed(ChronoDuration::days(jump))
                .ok_or_else(|| value_error("date out of range"))?;
        }
        if weekday_n.abs() > 1 {
            let extra = sign * (weekday_n.abs() - 1) * 7;
            date = date
                .checked_add_signed(ChronoDuration::days(extra))
                .ok_or_else(|| value_error("date out of range"))?;
        }
    }
    // time part
    let time = base.time();
    let micros = f("hours") * 3_600_000_000
        + f("minutes") * 60_000_000
        + f("seconds") * 1_000_000
        + f("microseconds");
    let mut dt = NaiveDateTime::new(date, time);
    if micros != 0 {
        dt = dt
            .checked_add_signed(ChronoDuration::microseconds(micros))
            .ok_or_else(|| value_error("datetime out of range"))?;
    }
    // produce a Date when the input was a date (time unchanged and zero)
    Ok(Value::Datetime(dt))
}

/// `dt + relativedelta(...)` / `dt - relativedelta(...)` (and rd +- rd),
/// called from the `+`/`-` operators. `None` when neither side is a
/// relativedelta.
pub fn try_add_relativedelta(a: &Value, b: &Value, sign: i64) -> Option<EvalResult<Value>> {
    let rd_of = |v: &Value| -> Option<Object> {
        marker(v, M_RELATIVEDELTA)
            .and_then(Value::as_object)
            .cloned()
    };
    if let Some(rd) = rd_of(b) {
        return Some(match a {
            Value::Datetime(dt) => apply_relativedelta(*dt, &rd, sign),
            Value::Date(d) => {
                let dt = NaiveDateTime::new(*d, chrono::NaiveTime::MIN);
                apply_relativedelta(dt, &rd, sign).map(|v| match v {
                    // date + relativedelta stays a date
                    Value::Datetime(new_dt) if new_dt.time() == chrono::NaiveTime::MIN => {
                        Value::Date(new_dt.date())
                    }
                    other => other,
                })
            }
            _ => type_err_pair(a, b),
        });
    }
    if let Some(rd) = rd_of(a) {
        if let Some(rd2) = rd_of(b) {
            // rd - rd (sign < 0) or rd + rd (sign > 0): combine fields
            return Some(combine_relativedeltas(&rd, &rd2, sign));
        }
        return None;
    }
    None
}

fn type_err_pair(a: &Value, b: &Value) -> EvalResult<Value> {
    Err(py_error(
        PyExceptionKind::TypeError,
        format!(
            "unsupported operand type(s): '{}' and '{}'",
            Value::type_name(a),
            Value::type_name(b)
        ),
    ))
}

fn combine_relativedeltas(a: &Object, b: &Object, sign: i64) -> EvalResult<Value> {
    let mut out = Object::new();
    for name in [
        "years",
        "months",
        "days",
        "leapdays",
        "weeks",
        "hours",
        "minutes",
        "seconds",
        "microseconds",
    ] {
        let x = a.get(name).and_then(Value::as_i64).unwrap_or(0);
        let y = sign * b.get(name).and_then(Value::as_i64).unwrap_or(0);
        out.insert(name.to_string(), Value::Int(x + y));
    }
    let weekday = a.get("weekday").and_then(Value::as_i64).unwrap_or(-1);
    let weekday_n = a.get("weekday_n").and_then(Value::as_i64).unwrap_or(0);
    out.insert("weekday".to_string(), Value::Int(weekday));
    out.insert("weekday_n".to_string(), Value::Int(weekday_n));
    Ok(marked(M_RELATIVEDELTA, Value::Object(out)))
}

fn days_in_month(y: i64, m: i64) -> u32 {
    let m = m.clamp(1, 12) as u32;
    let (y2, m2) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    (NaiveDate::from_ymd_opt(y2 as i32, m2, 1)
        .unwrap_or_else(|| NaiveDate::from_ymd_opt(y as i32, m, 28).unwrap())
        .signed_duration_since(NaiveDate::from_ymd_opt(y as i32, m, 1).unwrap())
        .num_days() as u32)
        .max(28)
}

/// `dateutil.parser.parse` / `isoparse` (a lenient subset: server formats and
/// ISO 8601).
fn dateutil_parse(v: &Value, iso: bool) -> EvalResult<Value> {
    let s = v.as_str().unwrap_or_default();
    let _ = iso;
    for fmt in [
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M",
        "%Y-%m-%d",
    ] {
        if let Ok(dt) = NaiveDateTime::parse_from_str(s, fmt) {
            return Ok(Value::Datetime(dt));
        }
    }
    if let Ok(d) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        return Ok(Value::Datetime(NaiveDateTime::new(
            d,
            chrono::NaiveTime::MIN,
        )));
    }
    // RFC 2822-ish, common in mail headers
    if let Ok(dt) = NaiveDateTime::parse_from_str(s, "%a, %d %b %Y %H:%M:%S") {
        return Ok(Value::Datetime(dt));
    }
    Err(value_error(format!(
        "Unknown string format: {s}"
    )))
}

// -- json --------------------------------------------------------------------

fn json_loads(args: &[Value]) -> EvalResult<Value> {
    let s = arg(args, 0, "loads")?
        .as_str()
        .ok_or_else(|| type_error("the JSON object must be str, not bytes"))?;
    serde_json::from_str::<serde_json::Value>(s)
        .map(Value::from_json)
        .map_err(|e| value_error(format!("{e}")))
}

fn json_dumps(args: &[Value]) -> EvalResult<Value> {
    let v = arg(args, 0, "dumps")?;
    let mut out = String::new();
    json_write(v, &mut out);
    Ok(Value::Str(out))
}

/// Python-shaped `json.dumps` output (`, `/`: ` separators, ASCII escapes).
fn json_write(v: &Value, out: &mut String) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Int(i) => out.push_str(&i.to_string()),
        Value::Float(x) => {
            if x.is_finite() {
                out.push_str(&odoo::value::py_float_repr(*x));
            } else {
                out.push_str("NaN");
            }
        }
        Value::Str(s) => json_string(s, out),
        Value::Binary(b) => {
            let s = String::from_utf8_lossy(b);
            json_string(&s, out)
        }
        Value::Date(d) => json_string(&d.to_string(), out),
        Value::Datetime(dt) => json_string(&dt.format("%Y-%m-%d %H:%M:%S").to_string(), out),
        Value::Timedelta(t) => json_string(&t.to_string(), out),
        Value::Array(items) | Value::Tuple(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                json_write(item, out);
            }
            out.push(']');
        }
        Value::Object(o) => {
            out.push('{');
            for (i, (k, val)) in o.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                json_string(k, out);
                out.push_str(": ");
                json_write(val, out);
            }
            out.push('}');
        }
    }
}

fn json_string(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c if (c as u32) > 127 => {
                let mut buf = [0u16; 2];
                for unit in c.encode_utf16(&mut buf) {
                    out.push_str(&format!("\\u{unit:04x}"));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

// -- time --------------------------------------------------------------------

fn time_strptime(args: &[Value]) -> EvalResult<Value> {
    let s = arg(args, 0, "strptime")?
        .as_str()
        .unwrap_or_default()
        .to_string();
    let fmt = arg(args, 1, "strptime")?
        .as_str()
        .unwrap_or_default()
        .to_string();
    let fmt = fmt.replace("%f", "%.f");
    match NaiveDateTime::parse_from_str(&s, &fmt) {
        Ok(dt) => Ok(ops::struct_time_of(dt)),
        Err(_) => match NaiveDate::parse_from_str(&s, &fmt) {
            Ok(d) => Ok(ops::struct_time_of(NaiveDateTime::new(
                d,
                chrono::NaiveTime::MIN,
            ))),
            Err(_) => Err(value_error(format!(
                "time data '{s}' does not match format '{fmt}'"
            ))),
        },
    }
}

fn time_strftime(args: &[Value]) -> EvalResult<Value> {
    let fmt = arg(args, 0, "strftime")?
        .as_str()
        .unwrap_or_default()
        .to_string();
    let dt = match args.get(1) {
        Some(t) => {
            let items = marker(t, M_STRUCT_TIME)
                .and_then(Value::as_slice)
                .ok_or_else(|| type_error("strftime() argument must be a struct_time"))?;
            let i = |k: usize| -> i64 { items.get(k).and_then(Value::as_i64).unwrap_or(0) };
            let time = chrono::NaiveTime::from_hms_micro_opt(
                i(3).clamp(0, 23) as u32,
                i(4).clamp(0, 59) as u32,
                i(5).clamp(0, 59) as u32,
                0,
            );
            NaiveDate::from_ymd_opt(i(0) as i32, i(1).clamp(1, 12) as u32, 1)
                .zip(time)
                .and_then(|(d, t)| d.checked_add_signed(ChronoDuration::days(i(2).saturating_sub(1))).map(|d| NaiveDateTime::new(d, t)))
                .ok_or_else(|| value_error("invalid struct_time"))?
        }
        None => local_now(),
    };
    ops::strftime_dt(dt, &fmt).map(Value::Str)
}

// ---------------------------------------------------------------------------
// Bound methods (`M_METHOD` dispatch)
// ---------------------------------------------------------------------------

/// `CALL` dispatch for bound methods; `recv` is mutable so mutating methods
/// (`append`, `update`, ...) work in the write-back path of `eval.rs`.
pub fn call_method(
    interp: &mut Interpreter,
    recv: &mut Value,
    id: &str,
    args: &[Value],
    kwargs: &Object,
) -> EvalResult<Value> {
    // static methods of builtin classes keep the class as receiver
    let fq_of_recv = marker(recv, M_BUILTIN).and_then(Value::as_str).map(String::from);
    if let Some(fq) = &fq_of_recv {
        if let Some(name) = id.strip_prefix(&format!("{fq}.")) {
            return builtin_static_method(interp, fq, name, recv, args, kwargs);
        }
    }
    // object-kind flags computed before the mutable match borrow
    let is_exc = matches!(&*recv, Value::Object(o) if o.contains_key(M_EXCEPTION));
    let marked_recv = is_marked(recv);
    match recv {
        Value::Str(s) => str_method(s, id.strip_prefix("str.").unwrap_or(id), args),
        Value::Array(_) => list_or_set_method(recv, id, args, kwargs, interp),
        Value::Tuple(items) => tuple_method(items, id.strip_prefix("tuple.").unwrap_or(id), args),
        Value::Object(o) => {
            if is_exc {
                return exception_method(recv, id);
            }
            if marked_recv {
                return marked_method(recv, id);
            }
            dict_method(o, id.strip_prefix("dict.").unwrap_or(id), args, kwargs)
        }
        Value::Date(d) => date_method(*d, id.strip_prefix("datetime.date.").unwrap_or(id), args),
        Value::Datetime(dt) => datetime_method(
            *dt,
            id.strip_prefix("datetime.datetime.").unwrap_or(id),
            args,
            kwargs,
        ),
        Value::Timedelta(t) => timedelta_method(
            *t,
            id.strip_prefix("datetime.timedelta.").unwrap_or(id),
            args,
        ),
        Value::Binary(b) => bytes_method(b, id.strip_prefix("bytes.").unwrap_or(id), args),
        _ => Err(type_error(format!(
            "'{}' object has no method '{id}'",
            Value::type_name(recv)
        ))),
    }
}

fn builtin_static_method(
    interp: &mut Interpreter,
    fq: &str,
    name: &str,
    recv: &Value,
    args: &[Value],
    kwargs: &Object,
) -> EvalResult<Value> {
    match (fq, name) {
        ("datetime.datetime", "now") => {
            let tz = args.first();
            match tz {
                Some(Value::Object(o)) if o.contains_key(M_TZ) => {
                    // now(tz): local wall clock in that zone (from UTC)
                    let name = marker(tz.unwrap(), M_TZ)
                        .and_then(Value::as_str)
                        .unwrap_or("UTC");
                    let utc = chrono::Utc::now().naive_utc();
                    return to_zone(utc, name);
                }
                _ => Ok(Value::Datetime(local_now())),
            }
        }
        ("datetime.datetime", "today") => Ok(Value::Datetime(local_now())),
        ("datetime.datetime", "utcnow") => {
            Ok(Value::Datetime(chrono::Utc::now().naive_utc()))
        }
        ("datetime.datetime", "fromtimestamp") | ("datetime.datetime", "utcfromtimestamp") => {
            let ts = arg(args, 0, "fromtimestamp")?.as_f64().unwrap_or(0.0);
            chrono::DateTime::from_timestamp(ts as i64, ((ts.fract()) * 1e9) as u32)
                .map(|d| Value::Datetime(d.naive_utc()))
                .ok_or_else(|| value_error("timestamp out of range"))
        }
        ("datetime.datetime", "strptime") => {
            let s = arg(args, 0, "strptime")?.as_str().unwrap_or_default();
            let fmt = arg(args, 1, "strptime")?.as_str().unwrap_or_default();
            let fmt = fmt.replace("%f", "%.f");
            NaiveDateTime::parse_from_str(s, &fmt)
                .map(Value::Datetime)
                .map_err(|_| {
                    value_error(format!(
                        "time data '{s}' does not match format '{fmt}'"
                    ))
                })
        }
        ("datetime.datetime", "combine") => {
            let d = arg(args, 0, "combine")?
                .as_date()
                .ok_or_else(|| type_error("combine() argument must be a date"))?;
            let t = arg(args, 1, "combine")?
                .as_datetime()
                .ok_or_else(|| type_error("combine() argument must be a datetime"))?;
            Ok(Value::Datetime(NaiveDateTime::new(d, t.time())))
        }
        ("datetime.date", "today") => Ok(Value::Date(today_date())),
        ("datetime.date", "fromtimestamp") => {
            let ts = arg(args, 0, "fromtimestamp")?.as_f64().unwrap_or(0.0);
            chrono::Local
                .timestamp_opt(ts as i64, 0)
                .single()
                .map(|d| Value::Date(d.date_naive()))
                .ok_or_else(|| value_error("timestamp out of range"))
        }
        ("datetime.date", "fromordinal") => {
            let ord = arg(args, 0, "fromordinal")?.as_i64().unwrap_or(1);
            NaiveDate::from_ymd_opt(1, 1, 1)
                .and_then(|d| d.checked_add_signed(ChronoDuration::days(ord - 1)))
                .map(Value::Date)
                .ok_or_else(|| value_error("ordinal out of range"))
        }
        ("datetime.date", "fromisoformat") => {
            let s = arg(args, 0, "fromisoformat")?.as_str().unwrap_or_default();
            NaiveDate::parse_from_str(s, "%Y-%m-%d")
                .map(Value::Date)
                .map_err(|_| value_error(format!("Invalid isoformat string: '{s}'")))
        }
        ("datetime.timezone", "utc") => Ok(marked(M_TZ, Value::Str("UTC".to_string()))),
        _ => {
            let _ = (interp, recv, kwargs);
            Err(type_error(format!(
                "type object '{fq}' has no attribute '{name}'"
            )))
        }
    }
}

/// Convert a naive-UTC datetime to a named zone's wall clock.
fn to_zone(utc: NaiveDateTime, name: &str) -> EvalResult<Value> {
    // the patched zoneinfo resolves legacy tz names
    let tz = crate::_monkeypatches::zoneinfo::resolve_timezone(name)
        .ok_or_else(|| value_error(format!("unknown timezone '{name}'")))?;
    let offset = tz.offset_from_utc_datetime(&utc).fix();
    Ok(Value::Datetime(utc + offset))
}

// -- str methods -------------------------------------------------------------

fn str_method(s: &str, name: &str, args: &[Value]) -> EvalResult<Value> {
    let as_str_arg = |i: usize| -> Option<&str> { args.get(i).and_then(Value::as_str) };
    let str_v = |t: String| Value::Str(t);
    let value: Value = match name {
        "upper" => str_v(s.to_uppercase()),
        "lower" => str_v(s.to_lowercase()),
        "casefold" => str_v(s.to_lowercase()),
        "title" => str_v(title_case(s)),
        "capitalize" => {
            let mut c = s.chars();
            let out = match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            };
            str_v(out)
        }
        "swapcase" => str_v(
            s.chars()
                .map(|c| {
                    if c.is_uppercase() {
                        c.to_lowercase().next().unwrap_or(c)
                    } else {
                        c.to_uppercase().next().unwrap_or(c)
                    }
                })
                .collect(),
        ),
        "strip" => str_v(match as_str_arg(0) {
            Some(chars) => s.trim_matches(|c| chars.contains(c)).to_string(),
            None => s.trim().to_string(),
        }),
        "lstrip" => str_v(match as_str_arg(0) {
            Some(chars) => s.trim_start_matches(|c| chars.contains(c)).to_string(),
            None => s.trim_start().to_string(),
        }),
        "rstrip" => str_v(match as_str_arg(0) {
            Some(chars) => s.trim_end_matches(|c| chars.contains(c)).to_string(),
            None => s.trim_end().to_string(),
        }),
        "split" => {
            let sep = as_str_arg(0);
            let maxsplit = args.get(1).and_then(Value::as_i64).unwrap_or(-1);
            py_split(s, sep, maxsplit, true)
        }
        "rsplit" => {
            let sep = as_str_arg(0);
            let maxsplit = args.get(1).and_then(Value::as_i64).unwrap_or(-1);
            py_split(s, sep, maxsplit, false)
        }
        "splitlines" => Value::Array(
            s.split('\n')
                .map(|l| Value::Str(l.trim_end_matches('\r').to_string()))
                .collect(),
        ),
        "join" => {
            let mut it = get_iter_arg(args, 0, "join")?;
            let mut parts = Vec::new();
            while let Some(v) = it.next() {
                match v {
                    Value::Str(p) => parts.push(p),
                    other => {
                        return Err(type_error(format!(
                            "sequence item: expected str instance, {} found",
                            Value::type_name(&other)
                        )))
                    }
                }
            }
            str_v(parts.join(s))
        }
        "replace" => {
            let old = as_str_arg(0).unwrap_or("");
            let new = as_str_arg(1).unwrap_or("");
            let count = args.get(2).and_then(Value::as_i64).unwrap_or(-1);
            str_v(if count < 0 {
                s.replace(old, new)
            } else {
                s.replacen(old, new, count as usize)
            })
        }
        "startswith" => {
            let prefix = as_str_arg(0).unwrap_or_default();
            Value::Bool(s.starts_with(prefix))
        }
        "endswith" => {
            let suffix = as_str_arg(0).unwrap_or_default();
            Value::Bool(s.ends_with(suffix))
        }
        "find" | "rfind" => {
            let sub = as_str_arg(0).unwrap_or_default();
            let idx = if name == "find" {
                s.find(sub)
            } else {
                s.rfind(sub)
            };
            Value::Int(idx.map(|i| char_index(s, i)).unwrap_or(-1))
        }
        "index" | "rindex" => {
            let sub = as_str_arg(0).unwrap_or_default();
            let idx = if name == "index" { s.find(sub) } else { s.rfind(sub) };
            match idx {
                Some(i) => Value::Int(char_index(s, i)),
                None => return Err(value_error("substring not found")),
            }
        }
        "count" => {
            let sub = as_str_arg(0).unwrap_or_default();
            if sub.is_empty() {
                Value::Int(s.chars().count() as i64 + 1)
            } else {
                Value::Int(s.matches(sub).count() as i64)
            }
        }
        "zfill" => {
            let w = args.get(0).and_then(Value::as_i64).unwrap_or(0) as usize;
            let len = s.chars().count();
            let zeros = "0".repeat(w.saturating_sub(len));
            str_v(if len >= w {
                s.to_string()
            } else if let Some(rest) = s.strip_prefix('-') {
                format!("-{zeros}{rest}")
            } else {
                format!("{zeros}{s}")
            })
        }
        "center" | "ljust" | "rjust" => {
            let w = args.get(0).and_then(Value::as_i64).unwrap_or(0) as usize;
            let fill = as_str_arg(1).unwrap_or(" ");
            let fill_c = fill.chars().next().unwrap_or(' ');
            let len = s.chars().count();
            let pad = |n: usize| fill_c.to_string().repeat(n);
            str_v(match name {
                "ljust" => format!("{s}{}", pad(w.saturating_sub(len))),
                "rjust" => format!("{}{s}", pad(w.saturating_sub(len))),
                _ => {
                    let total = w.saturating_sub(len);
                    let left = total / 2;
                    format!("{}{s}{}", pad(left), pad(total - left))
                }
            })
        }
        "partition" | "rpartition" => {
            let sep = as_str_arg(0).unwrap_or_default();
            let idx = if name == "partition" { s.find(sep) } else { s.rfind(sep) };
            match idx {
                Some(i) => {
                    let (head, tail) = s.split_at(i);
                    Value::Tuple(vec![
                        Value::Str(head.to_string()),
                        Value::Str(sep.to_string()),
                        Value::Str(tail[sep.len()..].to_string()),
                    ])
                }
                None => {
                    if name == "partition" {
                        Value::Tuple(vec![
                            Value::Str(s.to_string()),
                            Value::Str(String::new()),
                            Value::Str(String::new()),
                        ])
                    } else {
                        Value::Tuple(vec![
                            Value::Str(String::new()),
                            Value::Str(String::new()),
                            Value::Str(s.to_string()),
                        ])
                    }
                }
            }
        }
        "encode" => Value::Binary(s.as_bytes().to_vec()),
        "isdigit" | "isnumeric" | "isdecimal" => {
            Value::Bool(!s.is_empty() && s.chars().all(|c| c.is_ascii_digit()))
        }
        "isalpha" => Value::Bool(!s.is_empty() && s.chars().all(char::is_alphabetic)),
        "isalnum" => Value::Bool(!s.is_empty() && s.chars().all(|c| c.is_alphanumeric())),
        "isspace" => Value::Bool(!s.is_empty() && s.chars().all(char::is_whitespace)),
        "islower" => {
            Value::Bool(s.chars().any(|c| c.is_lowercase()) && !s.chars().any(char::is_uppercase))
        }
        "isupper" => {
            Value::Bool(s.chars().any(|c| c.is_uppercase()) && !s.chars().any(char::is_lowercase))
        }
        "istitle" => Value::Bool(title_case(s) == s && !s.is_empty()),
        "removeprefix" => str_v(
            s.strip_prefix(as_str_arg(0).unwrap_or_default())
                .unwrap_or(s)
                .to_string(),
        ),
        "removesuffix" => str_v(
            s.strip_suffix(as_str_arg(0).unwrap_or_default())
                .unwrap_or(s)
                .to_string(),
        ),
        _ => return Err(type_error(format!("'str' object has no attribute '{name}'"))),
    };
    Ok(value)
}

fn title_case(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut upper_next = true;
    for c in s.chars() {
        if c.is_alphabetic() {
            if upper_next {
                out.extend(c.to_uppercase());
            } else {
                out.extend(c.to_lowercase());
            }
            upper_next = false;
        } else {
            upper_next = true;
            out.push(c);
        }
    }
    out
}

fn char_index(s: &str, byte_idx: usize) -> i64 {
    s[..byte_idx].chars().count() as i64
}

/// Python `str.split` semantics.
fn py_split(s: &str, sep: Option<&str>, maxsplit: i64, from_left: bool) -> Value {
    let parts: Vec<String> = match sep {
        None => {
            // whitespace split
            let ws = |c: char| c.is_whitespace();
            if maxsplit < 0 {
                s.split_whitespace().map(String::from).collect()
            } else if from_left {
                let mut out: Vec<String> = Vec::new();
                let mut rest = s;
                for _ in 0..maxsplit {
                    let trimmed = rest.trim_start();
                    if trimmed.is_empty() {
                        break;
                    }
                    let end = trimmed
                        .find(ws)
                        .unwrap_or(trimmed.len());
                    out.push(trimmed[..end].to_string());
                    rest = &trimmed[end..];
                }
                let tail = rest.trim();
                if !tail.is_empty() || out.len() as i64 == maxsplit {
                    out.push(tail.to_string());
                }
                out
            } else {
                let mut out: Vec<String> = Vec::new();
                let mut rest = s;
                for _ in 0..maxsplit {
                    let trimmed = rest.trim_end();
                    if trimmed.is_empty() {
                        break;
                    }
                    let start = trimmed
                        .rfind(ws)
                        .map(|i| i + 1)
                        .unwrap_or(0);
                    out.insert(0, trimmed[start..].to_string());
                    rest = &trimmed[..start];
                }
                let tail = rest.trim();
                out.insert(0, tail.to_string());
                out
            }
        }
        Some("") => {
            return Value::Array(vec![Value::Str(s.to_string())]);
        }
        Some(sep) => {
            if maxsplit < 0 {
                s.split(sep).map(String::from).collect()
            } else if from_left {
                s.splitn(maxsplit as usize + 1, sep)
                    .map(String::from)
                    .collect()
            } else {
                let mut parts: Vec<String> = s
                    .rsplitn(maxsplit as usize + 1, sep)
                    .map(String::from)
                    .collect();
                parts.reverse();
                parts
            }
        }
    };
    Value::Array(parts.into_iter().map(Value::Str).collect())
}

fn get_iter_arg<'a>(
    args: &'a [Value],
    i: usize,
    who: &str,
) -> EvalResult<PyIter> {
    args.get(i)
        .ok_or_else(|| type_error(format!("{who} expected an iterable argument")))
        .and_then(get_iter)
}

// -- list / set methods ------------------------------------------------------

fn list_or_set_method(
    recv: &mut Value,
    id: &str,
    args: &[Value],
    kwargs: &Object,
    interp: &mut Interpreter,
) -> EvalResult<Value> {
    let Value::Array(items) = recv else {
        return Err(type_error("not a list"));
    };
    let name = id.strip_prefix("list.").unwrap_or(id);
    match name {
        "append" => {
            let v = arg(args, 0, "append")?.clone();
            items.push(v);
            Ok(Value::Null)
        }
        "extend" => {
            let v = arg(args, 0, "extend")?;
            let mut it = get_iter(v)?;
            while let Some(x) = it.next() {
                items.push(x);
            }
            Ok(Value::Null)
        }
        "insert" => {
            let i = args.first().and_then(Value::as_i64).unwrap_or(0);
            let v = arg(args, 1, "insert")?.clone();
            let idx = if i < 0 {
                (i + items.len() as i64).max(0) as usize
            } else {
                (i as usize).min(items.len())
            };
            items.insert(idx, v);
            Ok(Value::Null)
        }
        "remove" => {
            let v = arg(args, 0, "remove")?;
            let pos = items.iter().position(|x| x.py_eq(v)).ok_or_else(|| {
                value_error(format!("list.remove(x): x not in list"))
            })?;
            items.remove(pos);
            Ok(Value::Null)
        }
        "pop" => {
            let i = args.first().and_then(Value::as_i64).unwrap_or(-1);
            let idx = if i < 0 { items.len() as i64 + i } else { i };
            if idx < 0 || idx >= items.len() as i64 {
                return Err(py_error(PyExceptionKind::IndexError, "pop index out of range"));
            }
            Ok(items.remove(idx as usize))
        }
        "clear" => {
            items.clear();
            Ok(Value::Null)
        }
        "index" => {
            let v = arg(args, 0, "index")?;
            items
                .iter()
                .position(|x| x.py_eq(v))
                .map(|p| Value::Int(p as i64))
                .ok_or_else(|| value_error(format!("{v:?} is not in list")))
        }
        "count" => {
            let v = arg(args, 0, "count")?;
            Ok(Value::Int(items.iter().filter(|x| x.py_eq(v)).count() as i64))
        }
        "sort" => {
            let key = kw(kwargs, "key").cloned();
            let reverse = kw(kwargs, "reverse").map(Value::is_truthy).unwrap_or(false);
            let mut keyed: Vec<(Value, Value)> = Vec::with_capacity(items.len());
            for item in items.iter() {
                let k = match &key {
                    Some(k) => interp.call_value(k, &[item.clone()], &Object::new())?,
                    None => item.clone(),
                };
                keyed.push((k, item.clone()));
            }
            keyed.sort_by(|a, b| a.0.py_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
            if reverse {
                keyed.reverse();
            }
            *items = keyed.into_iter().map(|(_, v)| v).collect();
            Ok(Value::Null)
        }
        "reverse" => {
            items.reverse();
            Ok(Value::Null)
        }
        "copy" => Ok(Value::Array(items.clone())),
        "union" => {
            let mut out = items.clone();
            let mut it = get_iter(arg(args, 0, "union")?)?;
            while let Some(x) = it.next() {
                if !out.iter().any(|e| e.py_eq(&x)) {
                    out.push(x);
                }
            }
            Ok(Value::Array(out))
        }
        "intersection" | "difference" => {
            let other = {
                let mut it = get_iter(arg(args, 0, name)?)?;
                let mut out = Vec::new();
                while let Some(x) = it.next() {
                    out.push(x);
                }
                out
            };
            let filtered: Vec<Value> = items
                .iter()
                .filter(|x| {
                    let has = other.iter().any(|o| o.py_eq(x));
                    if name == "intersection" {
                        has
                    } else {
                        !has
                    }
                })
                .cloned()
                .collect();
            Ok(Value::Array(filtered))
        }
        "issubset" | "issuperset" => {
            let other = {
                let mut it = get_iter(arg(args, 0, name)?)?;
                let mut out = Vec::new();
                while let Some(x) = it.next() {
                    out.push(x);
                }
                out
            };
            let result = if name == "issubset" {
                items.iter().all(|x| other.iter().any(|o| o.py_eq(x)))
            } else {
                other.iter().all(|o| items.iter().any(|x| x.py_eq(o)))
            };
            Ok(Value::Bool(result))
        }
        "add" => {
            let v = arg(args, 0, "add")?.clone();
            if !items.iter().any(|x| x.py_eq(&v)) {
                items.push(v);
            }
            Ok(Value::Null)
        }
        "discard" => {
            let v = arg(args, 0, "discard")?;
            if let Some(pos) = items.iter().position(|x| x.py_eq(v)) {
                items.remove(pos);
            }
            Ok(Value::Null)
        }
        _ => Err(type_error(format!("'list' object has no attribute '{name}'"))),
    }
}

// -- tuple methods -----------------------------------------------------------

fn tuple_method(items: &[Value], name: &str, args: &[Value]) -> EvalResult<Value> {
    match name {
        "index" => {
            let v = arg(args, 0, "index")?;
            items
                .iter()
                .position(|x| x.py_eq(v))
                .map(|p| Value::Int(p as i64))
                .ok_or_else(|| value_error("tuple.index(x): x not in tuple"))
        }
        "count" => {
            let v = arg(args, 0, "count")?;
            Ok(Value::Int(items.iter().filter(|x| x.py_eq(v)).count() as i64))
        }
        _ => Err(type_error(format!(
            "'tuple' object has no attribute '{name}'"
        ))),
    }
}

// -- dict methods ------------------------------------------------------------

fn dict_method(
    o: &mut Object,
    name: &str,
    args: &[Value],
    kwargs: &Object,
) -> EvalResult<Value> {
    match name {
        "get" => {
            let key = dict_key(arg(args, 0, "get")?)?;
            Ok(match o.get(&key) {
                Some(v) => v.clone(),
                None => args.get(1).cloned().unwrap_or(Value::Null),
            })
        }
        "keys" => Ok(Value::Array(o.keys().map(|k| Value::Str(k.clone())).collect())),
        "values" => Ok(Value::Array(o.values().cloned().collect())),
        "items" => Ok(Value::Array(
            o.iter()
                .map(|(k, v)| Value::Tuple(vec![Value::Str(k.clone()), v.clone()]))
                .collect(),
        )),
        "update" => {
            if let Some(v) = args.first() {
                match v {
                    Value::Object(other) => {
                        for (k, val) in other {
                            o.insert(k.clone(), val.clone());
                        }
                    }
                    other => {
                        let mut it = get_iter(other)?;
                        while let Some(item) = it.next() {
                            let pair = item
                                .as_slice()
                                .ok_or_else(|| type_error("dict update element must be a pair"))?;
                            if pair.len() == 2 {
                                o.insert(dict_key(&pair[0])?, pair[1].clone());
                            }
                        }
                    }
                }
            }
            for (k, v) in kwargs {
                o.insert(k.clone(), v.clone());
            }
            Ok(Value::Null)
        }
        "pop" => {
            let key = dict_key(arg(args, 0, "pop")?)?;
            match o.shift_remove(&key) {
                Some(v) => Ok(v),
                None => match args.get(1) {
                    Some(d) => Ok(d.clone()),
                    None => Err(py_error(PyExceptionKind::KeyError, format!("{key:?}"))),
                },
            }
        }
        "popitem" => match o.pop() {
            Some((k, v)) => Ok(Value::Tuple(vec![Value::Str(k), v])),
            None => Err(py_error(PyExceptionKind::KeyError, "'dict' is empty")),
        },
        "setdefault" => {
            let key = dict_key(arg(args, 0, "setdefault")?)?;
            if let Some(v) = o.get(&key) {
                return Ok(v.clone());
            }
            let default = args.get(1).cloned().unwrap_or(Value::Null);
            o.insert(key, default.clone());
            Ok(default)
        }
        "clear" => {
            o.clear();
            Ok(Value::Null)
        }
        "copy" => Ok(Value::Object(o.clone())),
        _ => Err(type_error(format!(
            "'dict' object has no attribute '{name}'"
        ))),
    }
}

// -- bytes methods -----------------------------------------------------------

fn bytes_method(b: &[u8], name: &str, args: &[Value]) -> EvalResult<Value> {
    match name {
        "decode" => String::from_utf8(b.to_vec())
            .map(Value::Str)
            .map_err(|_| value_error("invalid utf-8 bytes")),
        "hex" => Ok(Value::Str(
            b.iter().map(|x| format!("{x:02x}")).collect::<String>(),
        )),
        "count" => {
            let v = arg(args, 0, "count")?;
            let needle = v.as_i64().map(|i| vec![i as u8]).unwrap_or_else(|| {
                v.as_binary().map(|s| s.to_vec()).unwrap_or_default()
            });
            if needle.is_empty() {
                Ok(Value::Int(b.len() as i64 + 1))
            } else {
                Ok(Value::Int(
                    b.windows(needle.len()).filter(|w| *w == needle.as_slice()).count() as i64,
                ))
            }
        }
        "index" | "find" => {
            let v = arg(args, 0, name)?;
            let needle = v.as_i64().map(|i| vec![i as u8]).unwrap_or_else(|| {
                v.as_binary().map(|s| s.to_vec()).unwrap_or_default()
            });
            let pos = if needle.is_empty() {
                Some(0usize)
            } else {
                b.windows(needle.len()).position(|w| w == needle.as_slice())
            };
            match pos {
                Some(p) => Ok(Value::Int(p as i64)),
                None => {
                    if name == "index" {
                        Err(value_error("substring not found"))
                    } else {
                        Ok(Value::Int(-1))
                    }
                }
            }
        }
        _ => Err(type_error(format!(
            "'bytes' object has no attribute '{name}'"
        ))),
    }
}

// -- date/datetime/timedelta methods ----------------------------------------

fn date_method(d: NaiveDate, name: &str, args: &[Value]) -> EvalResult<Value> {
    match name {
        "strftime" => {
            let fmt = arg(args, 0, "strftime")?.as_str().unwrap_or_default();
            ops::strftime_date(d, fmt).map(Value::Str)
        }
        "replace" => Ok(Value::Date(d)),
        "weekday" => Ok(Value::Int(ops::py_weekday(d))),
        "isoweekday" => Ok(Value::Int(ops::py_weekday(d) + 1)),
        "isoformat" => Ok(Value::Str(d.format("%Y-%m-%d").to_string())),
        "timetuple" => Ok(ops::struct_time_of(NaiveDateTime::new(
            d,
            chrono::NaiveTime::MIN,
        ))),
        _ => Err(type_error(format!(
            "'date' object has no attribute '{name}'"
        ))),
    }
}

fn datetime_method(
    dt: NaiveDateTime,
    name: &str,
    args: &[Value],
    kwargs: &Object,
) -> EvalResult<Value> {
    match name {
        "strftime" => {
            let fmt = arg(args, 0, "strftime")?.as_str().unwrap_or_default();
            ops::strftime_dt(dt, fmt).map(Value::Str)
        }
        "date" => Ok(Value::Date(dt.date())),
        "weekday" => Ok(Value::Int(ops::py_weekday(dt.date()))),
        "isoweekday" => Ok(Value::Int(ops::py_weekday(dt.date()) + 1)),
        "isoformat" => {
            let sep = args
                .first()
                .and_then(Value::as_str)
                .unwrap_or("T")
                .to_string();
            Ok(Value::Str(dt.format(&format!("%Y-%m-%d{sep}%H:%M:%S")).to_string()))
        }
        "timestamp" => Ok(Value::Float(
            dt.and_utc().timestamp() as f64 + dt.and_utc().timestamp_subsec_nanos() as f64 / 1e9,
        )),
        "timetuple" => Ok(ops::struct_time_of(dt)),
        "astimezone" => {
            let tz = arg(args, 0, "astimezone")?;
            let name = marker(tz, M_TZ)
                .and_then(Value::as_str)
                .unwrap_or("UTC");
            // our datetimes are stored as UTC
            to_zone(dt, name)
        }
        "replace" => {
            let get = |name: &str, default: i64| -> i64 {
                kw(kwargs, name).and_then(Value::as_i64).unwrap_or(default)
            };
            let date = NaiveDate::from_ymd_opt(
                get("year", dt.year() as i64) as i32,
                get("month", dt.month() as i64) as u32,
                get("day", dt.day() as i64) as u32,
            );
            let time = chrono::NaiveTime::from_hms_micro_opt(
                get("hour", dt.hour() as i64) as u32,
                get("minute", dt.minute() as i64) as u32,
                get("second", dt.second() as i64) as u32,
                get("microsecond", (dt.nanosecond() / 1_000) as i64) as u32,
            );
            match (date, time) {
                (Some(d), Some(t)) => Ok(Value::Datetime(NaiveDateTime::new(d, t))),
                _ => Err(value_error("invalid replace arguments")),
            }
        }
        _ => Err(type_error(format!(
            "'datetime' object has no attribute '{name}'"
        ))),
    }
}

fn timedelta_method(t: TimeDelta, name: &str, _args: &[Value]) -> EvalResult<Value> {
    match name {
        "total_seconds" => Ok(Value::Float(t.total_seconds())),
        _ => Err(type_error(format!(
            "'timedelta' object has no attribute '{name}'"
        ))),
    }
}

fn exception_method(recv: &Value, id: &str) -> EvalResult<Value> {
    let kind = marker(recv, M_EXCEPTION).and_then(Value::as_str).unwrap_or("Exception");
    let _ = id;
    Err(attribute_error(format!(
        "'{kind}' object has no attribute '{id}'"
    )))
}

fn marked_method(recv: &Value, id: &str) -> EvalResult<Value> {
    // relativedelta / struct_time / range objects expose no methods
    let _ = recv;
    Err(attribute_error(format!(
        "this object has no method '{id}'"
    )))
}

// ---------------------------------------------------------------------------
// Iteration
// ---------------------------------------------------------------------------

/// The materialised iterator of any iterable value (`GET_ITER`/`FOR_ITER`).
pub enum PyIter {
    Slice(std::vec::IntoIter<Value>),
    Chars(std::vec::IntoIter<char>),
    Range { cur: i64, stop: i64, step: i64 },
}

impl PyIter {
    pub fn next(&mut self) -> Option<Value> {
        match self {
            PyIter::Slice(it) => it.next(),
            PyIter::Chars(it) => it.next().map(|c| Value::Str(c.to_string())),
            PyIter::Range { cur, stop, step } => {
                if (*step > 0 && *cur < *stop) || (*step < 0 && *cur > *stop) {
                    let v = *cur;
                    *cur += *step;
                    Some(Value::Int(v))
                } else {
                    None
                }
            }
        }
    }
}

const MAX_ITER_ITEMS: usize = 10_000_000;

/// `iter()`.
pub fn get_iter(v: &Value) -> EvalResult<PyIter> {
    match v {
        Value::Array(items) | Value::Tuple(items) => {
            if items.len() > MAX_ITER_ITEMS {
                return Err(py_error(
                    PyExceptionKind::OverflowError,
                    "iterable too large",
                ));
            }
            Ok(PyIter::Slice(items.clone().into_iter()))
        }
        Value::Str(s) => Ok(PyIter::Chars(s.chars().collect::<Vec<_>>().into_iter())),
        Value::Object(o) => {
            if let Some(items) = marker(v, M_STRUCT_TIME).and_then(Value::as_slice) {
                return Ok(PyIter::Slice(items.to_vec().into_iter()));
            }
            if let Some(r) = marker(v, M_RANGE).and_then(Value::as_slice) {
                let (start, stop, step) = (
                    r.first().and_then(Value::as_i64).unwrap_or(0),
                    r.get(1).and_then(Value::as_i64).unwrap_or(0),
                    r.get(2).and_then(Value::as_i64).unwrap_or(1),
                );
                let len = range_len(start, stop, step);
                if len > MAX_ITER_ITEMS as i64 {
                    return Err(py_error(
                        PyExceptionKind::OverflowError,
                        "range() object too large to iterate",
                    ));
                }
                return Ok(PyIter::Range {
                    cur: start,
                    stop,
                    step,
                });
            }
            if is_marked(v) {
                return Err(type_error(format!(
                    "this object is not iterable"
                )));
            }
            Ok(PyIter::Slice(
                o.keys()
                    .map(|k| Value::Str(k.clone()))
                    .collect::<Vec<_>>()
                    .into_iter(),
            ))
        }
        Value::Binary(b) => Ok(PyIter::Slice(
            b.iter().map(|x| Value::Int(*x as i64)).collect::<Vec<_>>().into_iter(),
        )),
        _ => Err(type_error(format!(
            "'{}' object is not iterable",
            Value::type_name(v)
        ))),
    }
}

// ---------------------------------------------------------------------------
// repr / str of marked values
// ---------------------------------------------------------------------------

/// Python `repr()` of any value, aware of the internal markers.
pub fn py_repr_of(v: &Value) -> String {
    if let Some(r) = marker(v, M_MODULE_REPR).and_then(Value::as_str) {
        return r.to_string();
    }
    if let Some(fq) = marker(v, M_BUILTIN).and_then(Value::as_str) {
        return if is_class_fq(fq) {
            format!("<class '{fq}'>")
        } else {
            format!("<built-in function {}>", short_name(fq))
        };
    }
    if let Some(parts) = marker(v, M_FUNCTION).and_then(Value::as_slice) {
        let name = parts
            .get(1)
            .and_then(Value::as_str)
            .unwrap_or("<lambda>");
        return format!("<function {name}>");
    }
    if let Some(parts) = marker(v, M_METHOD).and_then(Value::as_slice) {
        let id = parts.get(1).and_then(Value::as_str).unwrap_or("?");
        return format!("<built-in method {}>", short_name(id));
    }
    if let Some(kind) = marker(v, M_EXCEPTION).and_then(Value::as_str) {
        let args = marker(v, M_EXCEPTION_ARGS)
            .and_then(Value::as_slice)
            .map(|a| a.to_vec())
            .unwrap_or_default();
        if args.is_empty() {
            return kind.to_string();
        }
        let joined = args
            .iter()
            .map(Value::py_repr)
            .collect::<Vec<_>>()
            .join(", ");
        if args.len() == 1 {
            return format!("{kind}({joined})");
        }
        return format!("{kind}(({joined}))");
    }
    if let Some(r) = marker(v, M_RANGE).and_then(Value::as_slice) {
        let (start, stop, step) = (
            r.first().and_then(Value::as_i64).unwrap_or(0),
            r.get(1).and_then(Value::as_i64).unwrap_or(0),
            r.get(2).and_then(Value::as_i64).unwrap_or(1),
        );
        if step == 1 {
            if start == 0 {
                return format!("range({stop})");
            }
            return format!("range({start}, {stop})");
        }
        return format!("range({start}, {stop}, {step})");
    }
    if let Some(items) = marker(v, M_STRUCT_TIME).and_then(Value::as_slice) {
        let names = [
            "tm_year", "tm_mon", "tm_mday", "tm_hour", "tm_min", "tm_sec", "tm_wday", "tm_yday",
            "tm_isdst",
        ];
        let fields = names
            .iter()
            .zip(items.iter())
            .map(|(n, v)| format!("{n}={v}"))
            .collect::<Vec<_>>()
            .join(", ");
        return format!("time.struct_time({fields})");
    }
    if let Some(rd) = marker(v, M_RELATIVEDELTA).and_then(Value::as_object) {
        return relativedelta_repr(rd);
    }
    if let Some(i) = marker(v, M_WEEKDAY).and_then(Value::as_i64) {
        return WEEKDAY_NAMES
            .get(i.max(0) as usize)
            .map(|s| s.to_string())
            .unwrap_or_else(|| "weekday".to_string());
    }
    if let Some(name) = marker(v, M_TZ).and_then(Value::as_str) {
        if name == "UTC" {
            return "tzutc()".to_string();
        }
        return format!("zoneinfo.ZoneInfo(key='{name}')");
    }
    v.py_repr()
}

fn relativedelta_repr(rd: &Object) -> String {
    let mut parts = Vec::new();
    for name in [
        "years",
        "months",
        "days",
        "leapdays",
        "weeks",
        "hours",
        "minutes",
        "seconds",
        "microseconds",
    ] {
        if let Some(v) = rd.get(name).and_then(Value::as_i64) {
            if v != 0 {
                parts.push(format!("{name}=+{v}"));
            }
        }
    }
    if parts.is_empty() {
        "relativedelta()".to_string()
    } else {
        format!("relativedelta({})", parts.join(", "))
    }
}

/// Python `str()` of any value, aware of the internal markers.
pub fn py_str_of(v: &Value) -> String {
    if marker(v, M_EXCEPTION).is_some() {
        let args = marker(v, M_EXCEPTION_ARGS)
            .and_then(Value::as_slice)
            .map(|a| a.to_vec())
            .unwrap_or_default();
        return exception_message(&args);
    }
    match v {
        Value::Object(_) if is_marked(v) => py_repr_of(v),
        _ => v.to_string(),
    }
}

// ---------------------------------------------------------------------------
// Wrapped modules (`wrap_module` results of evaluation.py)
// ---------------------------------------------------------------------------

fn module_value(name: &str, repr: String, attrs: Vec<(&str, Value)>) -> Value {
    let mut o = Object::new();
    o.insert(M_MODULE.to_string(), Value::Str(name.to_string()));
    o.insert(M_MODULE_REPR.to_string(), Value::Str(repr));
    for (k, v) in attrs {
        o.insert(k.to_string(), v);
    }
    Value::Object(o)
}

/// `wrap_module(module, attributes)` core: a module-like value exposing only
/// the whitelisted attributes (`evaluation.wrap_module` calls this).
pub fn wrap_module(module: &str, modfile: &str, attributes: &[(&str, Value)]) -> Value {
    let repr = format!("<wrapped '{module}' ({modfile})>");
    let attrs = attributes.iter().map(|(k, v)| (*k, v.clone())).collect();
    module_value(module, repr, attrs)
}

/// `datetime = wrap_module('datetime', ['date', 'datetime', ...])`.
pub fn datetime_module() -> Value {
    module_value(
        "datetime",
        "<wrapped 'datetime' ((built-in))>".to_string(),
        vec![
            ("date", builtin_value("datetime.date")),
            ("datetime", builtin_value("datetime.datetime")),
            ("time", builtin_value("datetime.time")),
            ("timedelta", builtin_value("datetime.timedelta")),
            ("timezone", builtin_value("datetime.timezone")),
            ("tzinfo", builtin_value("datetime.tzinfo")),
            ("MAXYEAR", Value::Int(9999)),
            ("MINYEAR", Value::Int(1)),
        ],
    )
}

/// `dateutil = wrap_module(dateutil, {...})` with the submodules imported.
pub fn dateutil_module() -> Value {
    let tz = module_value(
        "dateutil.tz",
        "<wrapped 'dateutil.tz' ((built-in))>".to_string(),
        vec![
            ("UTC", marked(M_TZ, Value::Str("UTC".to_string()))),
            ("tzutc", builtin_value("datetime.tzinfo")),
            ("gettz", builtin_value("dateutil.tz.gettz")),
        ],
    );
    let parser = module_value(
        "dateutil.parser",
        "<wrapped 'dateutil.parser' ((built-in))>".to_string(),
        vec![
            ("isoparse", builtin_value("dateutil.parser.isoparse")),
            ("parse", builtin_value("dateutil.parser.parse")),
        ],
    );
    let mut relativedelta_attrs = vec![(
        "relativedelta",
        builtin_value("dateutil.relativedelta.relativedelta"),
    )];
    for (i, name) in WEEKDAY_NAMES.iter().enumerate() {
        relativedelta_attrs.push((name, weekday_value(i)));
    }
    let relativedelta = module_value(
        "dateutil.relativedelta",
        "<wrapped 'dateutil.relativedelta' ((built-in))>".to_string(),
        relativedelta_attrs,
    );
    let mut rrule_attrs: Vec<(&str, Value)> = vec![
        ("rrule", builtin_value("dateutil.rrule.rrule")),
        ("rruleset", builtin_value("dateutil.rrule.rruleset")),
        ("rrulestr", builtin_value("dateutil.rrule.rrule")),
        ("YEARLY", Value::Int(0)),
        ("MONTHLY", Value::Int(1)),
        ("WEEKLY", Value::Int(2)),
        ("DAILY", Value::Int(3)),
        ("HOURLY", Value::Int(4)),
        ("MINUTELY", Value::Int(5)),
        ("SECONDLY", Value::Int(6)),
    ];
    for (i, name) in WEEKDAY_NAMES.iter().enumerate() {
        rrule_attrs.push((name, weekday_value(i)));
    }
    let rrule = module_value(
        "dateutil.rrule",
        "<wrapped 'dateutil.rrule' ((built-in))>".to_string(),
        rrule_attrs,
    );
    module_value(
        "dateutil",
        "<wrapped 'dateutil' ((built-in))>".to_string(),
        vec![("tz", tz), ("parser", parser), ("relativedelta", relativedelta), ("rrule", rrule)],
    )
}

/// `json = wrap_module(json, ['loads', 'dumps'])`.
pub fn json_module() -> Value {
    module_value(
        "json",
        "<wrapped 'json' ((built-in))>".to_string(),
        vec![
            ("loads", builtin_value("json.loads")),
            ("dumps", builtin_value("json.dumps")),
        ],
    )
}

/// `time = wrap_module(time, ['time', 'strptime', 'strftime', 'sleep'])`.
pub fn time_module() -> Value {
    module_value(
        "time",
        "<wrapped 'time' ((built-in))>".to_string(),
        vec![
            ("time", builtin_value("time.time")),
            ("strptime", builtin_value("time.strptime")),
            ("strftime", builtin_value("time.strftime")),
            ("sleep", builtin_value("time.sleep")),
            ("struct_time", builtin_value("time.struct_time")),
        ],
    )
}

/// `floor = math.floor` of the QWeb values (`ir_qweb._prepare_environment`).
pub fn math_floor_value() -> Value {
    builtin_value("math.floor")
}

/// `ceil = math.ceil` of the QWeb values (`ir_qweb._prepare_environment`).
pub fn math_ceil_value() -> Value {
    builtin_value("math.ceil")
}

/// Weekday arithmetic helper for tests.
pub fn weekday_name(idx: usize) -> &'static str {
    WEEKDAY_NAMES.get(idx).copied().unwrap_or("?")
}

