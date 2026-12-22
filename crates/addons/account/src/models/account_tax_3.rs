//! Port of `odoo/addons/account/models/account_tax.py` lines 1551-3053
//! (unit account-mdl-account_tax_3).
//!
//! The Python file holds three classes; this range only adds `@api.model`
//! methods to the single class `AccountTax` (`account.tax`, line 54). The
//! port registers them on the same model through a pure extension
//! (`ModelMeta::extending(&["account.tax"])`, see [`model`]), split by theme
//! (the Python order is kept inside each of them):
//! - [`model`]: the `ModelDef` description and the method registration;
//! - [`base_lines`]: the base-line preparation — Python L1551-1745;
//! - [`tax_details`]: `_add_tax_details_in_base_line(_s)` — Python
//!   L1747-1833;
//! - [`rounding`]: the target-factor distribution and the tax-details
//!   rounding — Python L1835-2332;
//! - [`grouping_keys`]: the accounting grouping keys — Python L2334-2404;
//! - [`accounting_data`]: the repartition-line data — Python L2406-2553;
//! - [`aggregate`]: the tax-details aggregator — Python L2559-2758;
//! - [`tax_totals`]: `_get_tax_totals_summary` — Python L2764-3053.
//!
//! The base lines and tax lines are Python dictionaries; the port carries
//! them as `Value` objects (a `Value::Object` per dict). The recordsets they
//! hold travel as ids (contract §14): a stored id as `Int` (or a list of
//! `Int`), a record under construction as the `__new_id__` object, an empty
//! recordset as `False`. The Python methods mutate those dicts in place;
//! through the dynamic calls the port returns the updated dicts instead (see
//! the status file, "For the integrator").
//!
//! The submodules carry explicit `#[path]` attributes: the unit crate includes
//! this file through a `#[path]` on `mod account_tax_3`, which makes implicit
//! submodule resolution look next to the including file instead of next to
//! this one. With the explicit paths both the unit crate and the real crate
//! (`src/models.rs` doing a plain `pub mod account_tax_3;`) resolve the same
//! files.

#[path = "account_tax_3/model.rs"]
pub mod model;
#[path = "account_tax_3/base_lines.rs"]
pub mod base_lines;
#[path = "account_tax_3/tax_details.rs"]
pub mod tax_details;
#[path = "account_tax_3/rounding.rs"]
pub mod rounding;
#[path = "account_tax_3/grouping_keys.rs"]
pub mod grouping_keys;
#[path = "account_tax_3/accounting_data.rs"]
pub mod accounting_data;
#[path = "account_tax_3/aggregate.rs"]
pub mod aggregate;
#[path = "account_tax_3/tax_totals.rs"]
pub mod tax_totals;

#[cfg(test)]
#[path = "account_tax_3/tests.rs"]
mod tests;

use odoo::prelude::*;
use odoo_orm::identifiers::Id;

// ---------------------------------------------------------------------------
// Dynamic-call shapes (a recordset cannot travel through `call`, contract §14)
// ---------------------------------------------------------------------------

/// The ids of a recordset as the `Value` a dynamic call carries. A stored id
/// travels as an `Int`, a record under construction as the `__new_id__`
/// object the ORM itself uses (see `NewId::to_value`); an empty recordset is
/// falsy (`False`), like in Python. A singleton travels as a bare `Int`, a
/// multi as a list.
pub(crate) fn ids_value(recs: &odoo_orm::records::Records) -> Value {
    match recs.len() {
        0 => Value::Bool(false),
        1 => recs.ids()[0].to_value(),
        _ => Value::from_vec(recs.ids().iter().map(Id::to_value)),
    }
}

/// The record ids a dynamic-call argument stands for (an id, an `__new_id__`
/// object, a list of those, or a falsy value).
pub(crate) fn ids_of_value(value: &Value) -> Vec<Id> {
    let mut ids = Vec::new();
    match value {
        Value::Int(_) | Value::Object(_) => {
            if let Ok(id) = Id::from_value(value) {
                ids.push(id);
            }
        }
        items @ (Value::Array(_) | Value::Tuple(_)) => {
            if let Some(items) = items.as_slice() {
                for item in items {
                    if let Ok(id) = Id::from_value(item) {
                        ids.push(id);
                    }
                }
            }
        }
        _ => {}
    }
    ids
}

// (`recs_of_value` / `call_recs`, the recordset counterparts of `ids_value` /
// `call_value`, are not needed by this unit — its dynamic calls all return
// plain values. The consumer units keep their own.)

// `call_recs` is not used by this unit (its dynamic calls all return plain
// values); the counterpart of `call_value` lives with the consumer units.

/// The ids of a recordset as the `Value` a dynamic call carries (a recordset
/// cannot travel through `call`, contract §14). An empty recordset gives
/// `False`, like a falsy Python recordset; a not-yet-saved record is an error.
pub(crate) fn rec_ids_value(recs: &odoo_orm::records::Records) -> OdooResult<Value> {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        match id.as_i64() {
            Some(id) => ids.push(Value::Int(id)),
            None => {
                return Err(OdooError::internal(
                    "cannot pass a not-yet-saved recordset through a dynamic call",
                ));
            }
        }
    }
    if ids.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::from_vec(ids))
}

/// The value of a dynamic-call result known to carry a value (`Ret::None`
/// reads as the falsy `False`; a recordset result reads as its ids).
pub(crate) fn call_value(ret: odoo_orm::method::Ret) -> Value {
    use odoo_orm::method::Ret;
    match ret {
        Ret::Value(value) => value,
        Ret::None => Value::Bool(false),
        Ret::Records(recs) => rec_ids_value(&recs).unwrap_or(Value::Bool(false)),
    }
}

/// The database ids a recordset-value stands for (Python `recordset.ids`):
/// only the stored ones, as Python skips the `NewId`s.
pub(crate) fn int_ids_of_value(value: &Value) -> Vec<i64> {
    ids_of_value(value).iter().filter_map(Id::as_i64).collect()
}

/// The `Value` of a list of stored ids (`recordset.ids`).
pub(crate) fn ids_list_value(ids: &[i64]) -> Value {
    Value::from_vec(ids.iter().map(|id| Value::Int(*id)).collect::<Vec<_>>())
}

/// Python `.id` of the recordset a value stands for: the id of a singleton,
/// `False` for an empty recordset, an internal error on a multi (Python's
/// `ensure_one`).
pub(crate) fn m2o_id_of(value: &Value) -> OdooResult<Value> {
    let ids = ids_of_value(value);
    match ids.len() {
        0 => Ok(Value::Bool(false)),
        1 => Ok(ids[0].to_value()),
        _ => Err(OdooError::internal(format!(
            "expected singleton, got a recordset of {} ids",
            ids.len()
        ))),
    }
}

/// `left |= right` on two recordset values (Python `recordset |= recordset`):
/// the ids of ``right`` appended after the ones of ``left`` that are not
/// already there (the port represents a recordset by its ids).
pub(crate) fn union_ids_values(left: &mut Value, right: &Value) {
    let mut ids = int_ids_of_value(left);
    for id in int_ids_of_value(right) {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    *left = ids_list_value(&ids);
}

/// A command triple as a `Value` (`(code, id, values)` — Python's
/// `Command.set(...)` tuples), for the `tax_ids` / `tax_tag_ids` of the
/// grouping keys.
pub(crate) fn command_triple(code: odoo::value::Command, middle: i64, value: Value) -> Value {
    Value::Tuple(vec![Value::Int(code.code()), Value::Int(middle), value])
}

// ---------------------------------------------------------------------------
// Value navigation (the Python dicts the base lines and tax details are)
// ---------------------------------------------------------------------------

/// `dict[key]` as an object, with Python's `KeyError` on a missing key or a
/// value of another type.
pub(crate) fn req_object<'a>(value: &'a Value, what: &str) -> OdooResult<&'a Object> {
    value
        .as_object()
        .ok_or_else(|| OdooError::internal(format!("{what} must be a dict, got {}", value.type_name())))
}

/// `dict[key]` as a mutable object.
pub(crate) fn req_object_mut<'a>(value: &'a mut Value, what: &str) -> OdooResult<&'a mut Object> {
    let type_name = value.type_name();
    match value.as_object_mut() {
        Some(object) => Ok(object),
        None => Err(OdooError::internal(format!("{what} must be a dict, got {type_name}"))),
    }
}

/// `list[i]` as a mutable slice, with Python's `TypeError` on another type.
pub(crate) fn req_slice_mut<'a>(value: &'a mut Value, what: &str) -> OdooResult<&'a mut Vec<Value>> {
    let type_name = value.type_name();
    match value.as_array_mut() {
        Some(items) => Ok(items),
        None => Err(OdooError::internal(format!("{what} must be a list, got {type_name}"))),
    }
}

/// A list the value holds, with Python's `TypeError` on another type.
pub(crate) fn req_slice<'a>(value: &'a Value, what: &str) -> OdooResult<&'a [Value]> {
    value
        .as_slice()
        .ok_or_else(|| OdooError::internal(format!("{what} must be a list, got {}", value.type_name())))
}

/// A float the value holds, with Python's `TypeError` on another type.
pub(crate) fn f64_of(value: &Value, what: &str) -> OdooResult<f64> {
    value
        .to_f64()
        .ok_or_else(|| OdooError::internal(format!("{what} is not a number ({})", value.py_repr())))
}

/// `dict[key]` as a float, with Python's `KeyError` on a missing key.
pub(crate) fn req_f64(object: &Object, key: &str) -> OdooResult<f64> {
    let value = object
        .get(key)
        .ok_or_else(|| OdooError::internal(format!("KeyError: {key:?}")))?;
    f64_of(value, key)
}

/// `dict[key]`, with Python's `KeyError` on a missing key.
pub(crate) fn req_value<'a>(object: &'a Object, key: &str) -> OdooResult<&'a Value> {
    object
        .get(key)
        .ok_or_else(|| OdooError::internal(format!("KeyError: {key:?}")))
}

/// `base_line['tax_details']` as an object.
pub(crate) fn tax_details_of(base_line: &Object) -> OdooResult<&Object> {
    req_object(
        base_line
            .get("tax_details")
            .ok_or_else(|| OdooError::internal("KeyError: base_line['tax_details']"))?,
        "base_line['tax_details']",
    )
}

/// `base_line['tax_details']` as a mutable object.
pub(crate) fn tax_details_mut<'a>(base_line: &'a mut Object) -> OdooResult<&'a mut Object> {
    req_object_mut(
        base_line
            .get_mut("tax_details")
            .ok_or_else(|| OdooError::internal("KeyError: base_line['tax_details']"))?,
        "base_line['tax_details']",
    )
}

/// `base_line['tax_details']['taxes_data']` as a mutable list.
pub(crate) fn taxes_data_mut<'a>(base_line: &'a mut Object) -> OdooResult<&'a mut Vec<Value>> {
    req_slice_mut(
        tax_details_mut(base_line)?
            .get_mut("taxes_data")
            .ok_or_else(|| OdooError::internal("KeyError: tax_details['taxes_data']"))?,
        "tax_details['taxes_data']",
    )
}

/// `base_line['tax_details']['taxes_data']` as a list.
pub(crate) fn taxes_data_of(base_line: &Object) -> OdooResult<&[Value]> {
    req_slice(
        tax_details_of(base_line)?
            .get("taxes_data")
            .ok_or_else(|| OdooError::internal("KeyError: tax_details['taxes_data']"))?,
        "tax_details['taxes_data']",
    )
}

/// Replace `base_line['tax_details']['taxes_data']` with the given dicts.
pub(crate) fn set_taxes_data(base_line: &mut Object, taxes_data: &[Object]) -> OdooResult<()> {
    *taxes_data_mut(base_line)? = taxes_data
        .iter()
        .map(|tax_data| Value::Object(tax_data.clone()))
        .collect();
    Ok(())
}

// ---------------------------------------------------------------------------
// An insertion-ordered `String -> V` map (the Python dicts keyed by grouping
// keys; `indexmap` is not a dependency of this crate — the port keeps a tiny
// local stand-in, like `OrderedIdMap` in account_partial_reconcile.rs)
// ---------------------------------------------------------------------------

/// A tiny insertion-ordered `String -> V` map: the iteration order is the
/// insertion order, like Python's dicts, and `insert` overwrites in place.
pub(crate) struct OrderedMap<V>(Vec<(String, V)>);

impl<V> OrderedMap<V> {
    pub fn new() -> OrderedMap<V> {
        OrderedMap(Vec::new())
    }

    /// Python: `d[key]`, `None` when missing.
    pub fn get(&self, key: &str) -> Option<&V> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    /// Python: `d[key]`, `None` when missing.
    pub fn get_mut(&mut self, key: &str) -> Option<&mut V> {
        self.0.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    /// `d.setdefault(key, default())`: the value of ``key``, inserting
    /// ``default()`` (in place, keeping the order) when missing.
    pub fn entry_or_insert_with(&mut self, key: impl AsRef<str>, default: impl FnOnce() -> V) -> &mut V {
        let key = key.as_ref();
        if let Some(position) = self.0.iter().position(|(k, _)| k == key) {
            return &mut self.0[position].1;
        }
        self.0.push((key.to_string(), default()));
        let last = self.0.len() - 1;
        &mut self.0[last].1
    }

    /// `d.setdefault(key, default)`.
    pub fn entry_or_insert(&mut self, key: impl AsRef<str>, default: V) -> &mut V {
        self.entry_or_insert_with(key, || default)
    }

    /// Python: `d[key] = value` — inserts at the end when the key is new,
    /// overwrites in place otherwise.
    pub fn insert(&mut self, key: impl Into<String>, value: V) {
        let key = key.into();
        if let Some(position) = self.0.iter().position(|(k, _)| *k == key) {
            self.0[position].1 = value;
        } else {
            self.0.push((key, value));
        }
    }

    /// Python: `d.items()`.
    pub fn iter(&self) -> impl Iterator<Item = (&String, &V)> {
        self.0.iter().map(|(k, v)| (k, v))
    }

    /// Python: `d.values()`.
    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.0.iter().map(|(_, v)| v)
    }

    /// Python: `d.keys()`.
    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.0.iter().map(|(k, _)| k)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

// ---------------------------------------------------------------------------
// Canonical JSON (the port's stand-in for a Python dict key or a
// `json.dumps(values, sort_keys=True, ensure_ascii=True, indent=None,
// separators=(',', ':'))` payload)
// ---------------------------------------------------------------------------

/// The canonical JSON of a value, with sorted keys and Python's
/// `ensure_ascii=True` escaping. Python dicts compare/hash
/// order-independently; the port renders every nested object with sorted keys
/// too, so equal values give equal strings.
pub(crate) fn dumps_sorted_ascii(value: &Value) -> String {
    let mut out = String::new();
    write_sorted_ascii(value, &mut out);
    out
}

fn write_sorted_ascii(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Int(i) => out.push_str(&i.to_string()),
        // Python json.dumps: floats via repr (`1.0`), non-finite as constants
        Value::Float(x) => {
            if x.is_nan() {
                out.push_str("NaN");
            } else if x.is_infinite() {
                out.push_str(if *x > 0.0 { "Infinity" } else { "-Infinity" });
            } else {
                out.push_str(&odoo::value::py_float_repr(*x));
            }
        }
        Value::Str(s) => write_json_str(s, out),
        // like Python json.dumps, which raises on bytes and dates
        Value::Binary(_) | Value::Date(_) | Value::Datetime(_) | Value::Timedelta(_) => {
            out.push_str(&format!("\"<unserializable {}>\"", value.type_name()));
        }
        Value::Array(items) | Value::Tuple(items) => {
            // a list keeps its order; only the object keys are sorted
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_sorted_ascii(item, out);
            }
            out.push(']');
        }
        Value::Object(o) => {
            // sort_keys=True: the keys in lexicographic order
            let mut keys: Vec<&String> = o.keys().collect();
            keys.sort();
            out.push('{');
            for (i, key) in keys.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_json_str(key, out);
                out.push(':');
                write_sorted_ascii(&o[key.as_str()], out);
            }
            out.push('}');
        }
    }
}

fn write_json_str(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{0c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            // ensure_ascii=True: every non-ASCII character is escaped (astral
            // characters as a UTF-16 surrogate pair), like Python's json.dumps
            c if (c as u32) > 0x7e => match c as u32 {
                0x10000..=0x10FFFF => {
                    let v = c as u32 - 0x10000;
                    let high = 0xD800 + (v >> 10);
                    let low = 0xDC00 + (v & 0x3FF);
                    out.push_str(&format!("\\u{:04x}\\u{:04x}", high, low));
                }
                _ => out.push_str(&format!("\\u{:04x}", c as u32)),
            },
            c => out.push(c),
        }
    }
    out.push('"');
}

// ---------------------------------------------------------------------------
// Python builtins this range uses
// ---------------------------------------------------------------------------

/// Python 3's builtin `round(x)`: nearest integer, ties going to the even
/// integer (the `round()` calls of `_normalize_target_factors` /
/// `_distribute_delta_amount_smoothly`). `odoo_tools::float_utils::round` is
/// the Python 2 shim (ties away from zero), which the `round()` of this range
/// is not.
/// INTEGRATION: use a shared `py3_round` helper once one exists in odoo-tools.
pub(crate) fn py_round3(x: f64) -> f64 {
    if x.is_nan() {
        return f64::NAN;
    }
    if !x.is_finite() || x == 0.0 {
        return 0.0;
    }
    let r = x.abs();
    let floor = r.floor();
    // `r - floor` is exact (Sterbenz), so the tie detection below is reliable.
    let diff = r - floor;
    let res = if diff > 0.5 {
        floor + 1.0
    } else if diff < 0.5 {
        floor
    } else {
        // exact tie: round towards the even neighbour
        let floor_is_odd = (floor / 2.0).fract() != 0.0;
        if floor_is_odd {
            floor + 1.0
        } else {
            floor
        }
    };
    if x < 0.0 {
        -res
    } else {
        res
    }
}

/// `float(f"1e-{precision_digits}")` — the rounding step of
/// `_distribute_delta_amount_smoothly` (parsed, so that the last bit matches
/// Python's `float("1e-3")`).
pub(crate) fn precision_rounding_of(precision_digits: i64) -> OdooResult<f64> {
    format!("1e-{precision_digits}")
        .parse::<f64>()
        .map_err(|_| OdooError::internal(format!("invalid precision_digits {precision_digits}")))
}

/// The currency records a base-line value stands for (`res.currency`).
pub(crate) fn currency_recs(recs: &odoo_orm::records::Records, value: &Value) -> odoo_orm::records::Records {
    recs.model("res.currency").browse(ids_of_value(value))
}

/// `currency.round(amount)` through the dynamic dispatch.
pub(crate) async fn currency_round(currency: &odoo_orm::records::Records, amount: f64) -> OdooResult<f64> {
    Ok(call_value(
        currency.call("round", &[Value::from(amount)], &Object::new()).await?,
    )
    .to_f64()
    .unwrap_or(0.0))
}

/// `currency.is_zero(amount)` through the dynamic dispatch.
pub(crate) async fn currency_is_zero(currency: &odoo_orm::records::Records, amount: f64) -> OdooResult<bool> {
    Ok(call_value(
        currency.call("is_zero", &[Value::from(amount)], &Object::new()).await?,
    )
    .is_truthy())
}

/// `currency.decimal_places`.
pub(crate) async fn currency_decimal_places(currency: &odoo_orm::records::Records) -> OdooResult<i64> {
    Ok(currency.get("decimal_places").await?.to_i64().unwrap_or(0))
}

#[cfg(test)]
mod entry_tests {
    use super::*;
    use odoo_orm::identifiers::NewId;

    #[test]
    fn test_py_round3_is_half_even() {
        // Python 3 builtin round: ties go to the even neighbour
        assert_eq!(py_round3(0.5), 0.0);
        assert_eq!(py_round3(1.5), 2.0);
        assert_eq!(py_round3(2.5), 2.0);
        assert_eq!(py_round3(12.5), 12.0);
        assert_eq!(py_round3(-0.5), -0.0);
        assert_eq!(py_round3(30.0), 30.0);
        // no tie: nearest
        assert_eq!(py_round3(0.4), 0.0);
        assert_eq!(py_round3(0.6), 1.0);
        // the odoo_tools shim would give 1.0 here (ties away from zero)
        assert_ne!(py_round3(0.5), odoo_tools::float_utils::round(0.5));
    }

    #[test]
    fn test_precision_rounding_of_matches_float_format() {
        // float(f"1e-3") == 0.001
        assert_eq!(precision_rounding_of(0).unwrap(), 1.0);
        assert_eq!(precision_rounding_of(3).unwrap(), 0.001);
        assert_eq!(precision_rounding_of(2).unwrap(), 0.01);
    }

    #[test]
    fn test_dumps_sorted_ascii_matches_json_dumps() {
        let object = vals! {"b": 1, "a": "é"};
        assert_eq!(dumps_sorted_ascii(&Value::Object(object)), r#"{"a":"\u00e9","b":1}"#);
    }

    #[test]
    fn test_ids_shapes_round_trip() {
        // a stored id, a list of stored ids, a falsy value
        assert_eq!(ids_of_value(&Value::Int(7)), vec![Id::Db(7)]);
        assert_eq!(ids_of_value(&v!([1, 2])), vec![Id::Db(1), Id::Db(2)]);
        assert!(ids_of_value(&Value::Bool(false)).is_empty());
        // the `__new_id__` object the ORM carries through ordinary values
        let new_id = Id::New(NewId::with_origin_and_ref(42, "line_1"));
        let value = new_id.to_value();
        let ids = ids_of_value(&value);
        assert_eq!(ids.len(), 1);
        assert!(ids[0].is_new());
        assert_eq!(ids[0].origin(), Some(42));
    }

    #[test]
    fn test_union_ids_values_and_m2o_id() {
        let mut left = v!([3, 5]);
        union_ids_values(&mut left, &v!([5, 7]));
        assert_eq!(left, v!([3, 5, 7]));
        assert_eq!(m2o_id_of(&Value::Int(4)).unwrap(), Value::Int(4));
        assert_eq!(m2o_id_of(&v!([4])).unwrap(), Value::Int(4));
        assert_eq!(m2o_id_of(&Value::Bool(false)).unwrap(), Value::Bool(false));
        assert!(m2o_id_of(&v!([4, 5])).is_err());
    }

    #[test]
    fn test_command_triple_is_the_python_tuple() {
        // Command.set([7]) == (6, 0, [7])
        assert_eq!(
            command_triple(odoo::value::Command::Set, 0, v!([7])),
            Value::Tuple(vec![Value::Int(6), Value::Int(0), v!([7])])
        );
    }
}
