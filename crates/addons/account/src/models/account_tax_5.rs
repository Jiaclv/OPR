//! Port of `odoo/addons/account/models/account_tax.py` lines 4541-5313 (unit
//! account-mdl-account_tax_5).
//!
//! The range has two parts:
//! - lines 4541-5240: the tail of `class AccountTax(models.Model)`
//!   (`account.tax`, declared at line 54 by unit
//!   account-mdl-account_tax_2): a pure `_inherit = 'account.tax'` extension
//!   ([`AccountTaxPart5`]) registering only the methods whose `def` lies in
//!   the range — the gross-total / discount rounding helpers (unit
//!   account-mdl-account_tax_4 ends at line 4539 with
//!   `_get_gross_total_without_tax`), the legacy `compute_all` API, the
//!   company filter, the delete guard and the tax-retrieval plans used by the
//!   document import;
//! - lines 5243-5313: the definition of `AccountTaxRepartitionLine`
//!   (`account.tax.repartition.line`), ported in [`repartition_line`].
//!
//! The base lines and tax lines are Python dictionaries; the port carries
//! them as `Value` objects (a `Value::Object` per dict), with the recordsets
//! they hold travelling as ids (contract §14) — the convention of units
//! account-mdl-account_tax_3/4, whose methods several of these methods call
//! dynamically (`_prepare_base_line_for_taxes_computation`,
//! `_add_tax_details_in_base_line`, `_aggregate_base_lines_*`,
//! `_distribute_delta_amount_smoothly`, ...). The Python methods mutate those
//! dicts in place; through the dynamic calls the port returns the updated
//! dicts instead (see the status file, "Deviations").
//!
//! The submodules carry explicit `#[path]` attributes: the unit crate includes
//! this file through a `#[path]` on `mod account_tax_5`, which makes implicit
//! submodule resolution look next to the including file instead of next to
//! this one. With the explicit paths both the unit crate and the real crate
//! (`src/models.rs` doing a plain `pub mod account_tax_5;`) resolve the same
//! files.

#[path = "account_tax_5/rounding.rs"]
pub mod rounding;
#[path = "account_tax_5/legacy.rs"]
pub mod legacy;
#[path = "account_tax_5/import_retrieve.rs"]
pub mod import_retrieve;
#[path = "account_tax_5/repartition_line.rs"]
pub mod repartition_line;

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::identifiers::Id;
use odoo_orm::method::{Method, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;
use odoo_tools::float_utils::{float_is_zero, float_round, RoundingMethod};

// ---------------------------------------------------------------------------
// Dynamic-call shapes (a recordset cannot travel through `call`, contract §14;
// the same convention as units account-mdl-account_tax_3/4, which units
// cannot reference)
// ---------------------------------------------------------------------------

/// The ids of a recordset as the `Value` a dynamic call carries: a stored id
/// travels as an `Int`, a multi as a list of `Int`s, an empty recordset is
/// falsy (`False`), like in Python.
pub(crate) fn ids_value(recs: &Records) -> Value {
    match recs.len() {
        0 => Value::Bool(false),
        1 => recs.ids()[0].to_value(),
        _ => Value::from_vec(recs.ids().iter().map(Id::to_value).collect::<Vec<_>>()),
    }
}

/// The record ids a dynamic-call argument stands for (an id, a list of ids or
/// a falsy value).
pub(crate) fn ids_of_value(value: &Value) -> Vec<Id> {
    let mut ids = Vec::new();
    match value {
        Value::Int(id) => ids.push(Id::Db(*id)),
        items @ (Value::Array(_) | Value::Tuple(_)) => {
            if let Some(items) = items.as_slice() {
                ids.extend(items.iter().filter_map(|v| v.as_i64().map(Id::Db)));
            }
        }
        _ => {}
    }
    ids
}

/// Browse the ids a dynamic-call argument stands for on ``model`` (the
/// counterpart of [`ids_value`]).
pub(crate) fn recs_of_value(value: &Value, model: &Records) -> Records {
    model.browse(ids_of_value(value))
}

/// Python `.id` of the recordset a value stands for: the id of a singleton,
/// `False` for an empty recordset, an internal error on a multi (Python's
/// `ensure_one` on `.id`).
pub(crate) fn record_id_value(value: &Value, what: &str) -> OdooResult<Value> {
    let ids = ids_of_value(value);
    match ids.len() {
        0 => Ok(Value::Bool(false)),
        1 => Ok(ids[0].to_value()),
        _ => Err(OdooError::internal(format!("{what}: expected a singleton, got {} ids", ids.len()))),
    }
}

/// The value of a dynamic-call result known to carry a value (`Ret::None`
/// reads as the falsy `False`; a recordset result reads as its ids).
pub(crate) fn call_value(ret: Ret) -> Value {
    match ret {
        Ret::Value(value) => value,
        Ret::None => Value::Bool(false),
        Ret::Records(recs) => ids_value(&recs),
    }
}

/// The updated base line a mutator call of unit account-mdl-account_tax_3
/// returns (the Python methods mutate the dicts in place; the port returns
/// the updated dict instead). A result that does not carry a dict (the Python
/// `None` return) keeps the local copy.
pub(crate) fn updated_base_line(ret: Ret, base_line: Value) -> Value {
    match ret {
        Ret::Value(value) if value.as_object().is_some() => value,
        _ => base_line,
    }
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
    if !matches!(value, Value::Object(_)) {
        return Err(OdooError::internal(format!("{what} must be a dict, got {}", value.type_name())));
    }
    Ok(value
        .as_object_mut()
        .expect("the value was checked to be a dict above"))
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

/// `base_line['tax_details']` as an object (Python `KeyError` when missing).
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

/// A list of `(first, second)` pairs the value holds — Python iterates the
/// list of tuples `_aggregate_base_lines_tax_details` returns. Both the
/// `Array` and the `Tuple` encodings of a pair are accepted.
pub(crate) fn pair_items(value: &Value, what: &str) -> OdooResult<Vec<(Value, Value)>> {
    let items = value
        .as_slice()
        .ok_or_else(|| OdooError::internal(format!("{what} must be a list, got {}", value.type_name())))?;
    let mut pairs = Vec::with_capacity(items.len());
    for item in items {
        let pair = item
            .as_slice()
            .filter(|pair| pair.len() == 2)
            .ok_or_else(|| OdooError::internal(format!("{what} must hold (base_line, values) pairs")))?;
        pairs.push((pair[0].clone(), pair[1].clone()));
    }
    Ok(pairs)
}

// ---------------------------------------------------------------------------
// Canonical JSON (the port's stand-in for a Python dict key and for the
// `repr()` cache keys of `_import_retrieve_tax`)
// ---------------------------------------------------------------------------

/// The canonical JSON of a value, with sorted keys and Python's
/// `ensure_ascii=True` escaping: equal Python values give equal strings.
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
            // ensure_ascii=True: every non-ASCII character is escaped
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

/// Python 3's builtin `round(x)`: nearest integer, ties going to the even
/// integer (the `round()` of `_round_raw_gross_total_excluded_and_discount`).
/// `odoo_tools::float_utils::round` is the Python 2 shim (ties away from
/// zero), which this call site is not.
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

// ---------------------------------------------------------------------------
// Rounding (`tools.misc.float_round` / `float_is_zero`, HALF-UP like the
// Python defaults) and currency calls
// ---------------------------------------------------------------------------

/// `float_round(value, precision_digits=digits)` — the Python default
/// `rounding_method='HALF-UP'`.
pub(crate) fn round_digits(value: f64, precision_digits: i64) -> OdooResult<f64> {
    float_round(value, Some(precision_digits), None, RoundingMethod::HalfUp)
}

/// `float_round(value, precision_rounding=rounding)`.
pub(crate) fn round_precision(value: f64, precision_rounding: f64) -> OdooResult<f64> {
    float_round(value, None, Some(precision_rounding), RoundingMethod::HalfUp)
}

/// `float_is_zero(value, precision_digits=digits)`.
pub(crate) fn is_zero_digits(value: f64, precision_digits: i64) -> OdooResult<bool> {
    float_is_zero(value, Some(precision_digits), None)
}

/// The `res.currency` recordset a base-line/currency value stands for.
pub(crate) fn currency_of(recs: &Records, value: &Value) -> Records {
    recs.model("res.currency").browse(ids_of_value(value))
}

/// `currency.round(amount)` on a `res.currency` recordset.
pub(crate) async fn currency_round(currency: &Records, amount: f64) -> OdooResult<f64> {
    let rounded = call_value(currency.call("round", &[Value::from(amount)], &Object::new()).await?);
    rounded
        .to_f64()
        .ok_or_else(|| OdooError::internal("res.currency.round did not return a float"))
}

// ---------------------------------------------------------------------------
// The unit account-mdl-account_tax_3/4 helpers the range calls (`self._...`):
// dynamic calls, since the units are separate. `_aggregate_base_lines_tax_details`
// takes a grouping *callable*, which cannot travel through a dynamic call
// (contract §13) — the call sites of this range all use the no-filter
// `lambda base_line, tax_data: True`, which the port drives through unit
// account-mdl-account_tax_3's aggregation helpers ([`Grouping::Global`]).
// ---------------------------------------------------------------------------

/// `self._aggregate_base_lines_tax_details(base_lines, grouping_function)`
/// with the always-True grouping function of this range
/// (account_tax.py:4468/4673/4771): a list of
/// `[base_line, {grouping_key_json: values}]` pairs, the grouping keys carried
/// as their canonical JSON (see `dumps_sorted_ascii`).
pub(crate) async fn aggregate_base_lines_tax_details(recs: &Records, base_lines: &Value) -> OdooResult<Value> {
    let base_line_objects = base_lines
        .as_slice()
        .ok_or_else(|| {
            OdooError::internal("_aggregate_base_lines_tax_details expects a list of base lines")
        })?
        .iter()
        .map(Object::from_value)
        .collect::<OdooResult<Vec<_>>>()?;
    let pairs = crate::models::account_tax_3::aggregate::aggregate_base_lines_tax_details(
        recs,
        &base_line_objects,
        crate::models::account_tax_3::aggregate::Grouping::Global,
    )
    .await?;
    Ok(crate::models::account_tax_3::aggregate::pairs_to_value(&pairs))
}

/// `self._aggregate_base_lines_aggregated_values(base_lines_aggregated_values)`
/// (unit account-mdl-account_tax_3): pure data in and out. The result is
/// Python's `{grouping_key: values}` mapping, the grouping keys carried as
/// their canonical JSON.
pub(crate) async fn aggregate_base_lines_aggregated_values(
    recs: &Records,
    base_lines_aggregated_values: &Value,
) -> OdooResult<Value> {
    Ok(call_value(
        recs
            .call("_aggregate_base_lines_aggregated_values", &[base_lines_aggregated_values.clone()], &Object::new())
            .await?,
    ))
}

/// `self._get_delta_amount_to_reach_target(target_amount=..., target_currency=...,
/// raw_current_amount=..., raw_current_amount_precision_digits=...)` (unit
/// account-mdl-account_tax_4): pure data in and out.
pub(crate) async fn get_delta_amount_to_reach_target(
    recs: &Records,
    target_amount: f64,
    target_currency: &Value,
    raw_current_amount: f64,
    raw_current_amount_precision_digits: i64,
) -> OdooResult<f64> {
    let delta = call_value(
        recs
            .call(
                "_get_delta_amount_to_reach_target",
                &[],
                &vals! {
                    "target_amount": target_amount,
                    "target_currency": target_currency.clone(),
                    "raw_current_amount": raw_current_amount,
                    "raw_current_amount_precision_digits": raw_current_amount_precision_digits,
                },
            )
            .await?,
    );
    delta
        .to_f64()
        .ok_or_else(|| OdooError::internal("_get_delta_amount_to_reach_target did not return a float"))
}

/// `self._distribute_delta_amount_smoothly(precision_digits=..., delta_amount=...,
/// target_factors=...)` (unit account-mdl-account_tax_3): pure data in and
/// out. The target factors carry `'factor'` plus the entry to mutate
/// (`'base_line'` or `'aggregated_values'`); the result is Python's list of
/// floats, one per factor.
pub(crate) async fn distribute_delta_amount_smoothly(
    recs: &Records,
    precision_digits: i64,
    delta_amount: f64,
    target_factors: Value,
) -> OdooResult<Vec<f64>> {
    let amounts = call_value(
        recs
            .call(
                "_distribute_delta_amount_smoothly",
                &[],
                &vals! {
                    "precision_digits": precision_digits,
                    "delta_amount": delta_amount,
                    "target_factors": target_factors,
                },
            )
            .await?,
    );
    let items = amounts
        .as_slice()
        .ok_or_else(|| OdooError::internal("_distribute_delta_amount_smoothly did not return a list"))?
        .to_vec();
    let mut amounts = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        amounts.push(
            item.to_f64()
                .ok_or_else(|| OdooError::internal(format!("amount #{index} is not a float")))?,
        );
    }
    Ok(amounts)
}

// ---------------------------------------------------------------------------
// Identity matching of the base lines (the aggregation results of unit
// account-mdl-account_tax_3 carry *copies* of the base lines, while the
// Python structures alias the same dicts; the port matches a copied base line
// back to its position in the owned list by canonical JSON, in encounter
// order, which is the Python order for the always-True grouping used here —
// each base line occurs exactly once in it)
// ---------------------------------------------------------------------------

/// The encounter-order queues of the positions of an owned base-lines list,
/// keyed by the canonical JSON of each base line.
pub(crate) fn base_line_index_queues(base_lines: &[Value]) -> HashMap<String, VecDeque<usize>> {
    let mut queues: HashMap<String, VecDeque<usize>> = HashMap::new();
    for (index, base_line) in base_lines.iter().enumerate() {
        queues
            .entry(dumps_sorted_ascii(base_line))
            .or_default()
            .push_back(index);
    }
    queues
}

/// `base_lines[index]['tax_details'][field] += increment` on an owned
/// base-lines list.
pub(crate) fn add_to_base_line_tax_field(
    base_lines: &mut [Value],
    index: usize,
    field: &str,
    increment: f64,
) -> OdooResult<()> {
    let base_line = base_lines
        .get_mut(index)
        .ok_or_else(|| OdooError::internal(format!("base line #{index} is out of range")))?;
    let tax_details = tax_details_mut(
        base_line
            .as_object_mut()
            .ok_or_else(|| OdooError::internal("base line must be a dict"))?,
    )?;
    let current = req_f64(tax_details, field)?;
    tax_details.insert(field.to_string(), Value::from(current + increment));
    Ok(())
}

// ---------------------------------------------------------------------------
// `class AccountTax(models.Model)` (account_tax.py:54), the part of the file
// this unit ports (lines 4541-5240): the range declares no `_name` and no
// field, it only adds methods to `account.tax`.
// ---------------------------------------------------------------------------

/// The methods of `AccountTax` whose `def` lies in lines 4541-5240 of
/// `account_tax.py`, registered as a pure `_inherit = 'account.tax'`
/// extension.
pub struct AccountTaxPart5;

impl ModelDef for AccountTaxPart5 {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        // a pure extension: no `_name`, only the `_inherit`
        ModelMeta::extending(&["account.tax"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        // the range declares no field of its own
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // === GROSS TOTAL / DISCOUNT ROUNDING (rounding.rs) ===
            // account_tax.py:4542-4887
            Method::new("_get_price_unit_without_tax", rounding::_get_price_unit_without_tax).model(),
            Method::new("_get_discount_amount_without_tax", rounding::_get_discount_amount_without_tax).model(),
            Method::new(
                "_add_and_round_raw_gross_total_excluded_and_discount",
                rounding::_add_and_round_raw_gross_total_excluded_and_discount,
            )
            .model(),
            Method::new(
                "_round_raw_gross_total_excluded_and_discount",
                rounding::_round_raw_gross_total_excluded_and_discount,
            )
            .model(),
            Method::new("_round_raw_tax_amounts", rounding::_round_raw_tax_amounts).model(),
            // === LEGACY `compute_all` API AND COMPANY HELPERS (legacy.rs) ===
            // account_tax.py:4893-5063
            Method::new("flatten_taxes_hierarchy", legacy::flatten_taxes_hierarchy),
            Method::new("get_tax_tags", legacy::get_tax_tags),
            Method::new("compute_all", legacy::compute_all),
            Method::new("_filter_taxes_by_company", legacy::_filter_taxes_by_company),
            Method::new("_fix_tax_included_price", legacy::_fix_tax_included_price).model(),
            Method::new("_fix_tax_included_price_company", legacy::_fix_tax_included_price_company).model(),
            Method::new("_get_description_plaintext", legacy::_get_description_plaintext),
            Method::new("unlink_except_tax_used", legacy::unlink_except_tax_used).ondelete(false),
            // === DOCUMENT-IMPORT TAX RETRIEVAL (import_retrieve.rs) ===
            // account_tax.py:5066-5240
            Method::new(
                "_import_retrieve_tax_from_account_default_tax",
                import_retrieve::_import_retrieve_tax_from_account_default_tax,
            )
            .model(),
            Method::new(
                "_import_retrieve_tax_from_predicted_tax",
                import_retrieve::_import_retrieve_tax_from_predicted_tax,
            )
            .model(),
            Method::new(
                "_import_retrieve_tax_from_price_include_exclude",
                import_retrieve::_import_retrieve_tax_from_price_include_exclude,
            )
            .model(),
            Method::new(
                "_import_retrieve_tax_from_fixed_allowance_charge",
                import_retrieve::_import_retrieve_tax_from_fixed_allowance_charge,
            )
            .model(),
            Method::new("_import_retrieve_tax", import_retrieve::_import_retrieve_tax).model(),
        ]
    }
}

/// The model classes of this unit file, in the order of the Python file: the
/// pure extension of `account.tax` (lines 4541-5240), then the definition of
/// `account.tax.repartition.line` (lines 5243-5313).
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(AccountTaxPart5), Arc::new(repartition_line::AccountTaxRepartitionLine)]
}

// ---------------------------------------------------------------------------
// Tests: the module description and the pure-logic helpers. The method tests
// live in the submodules, on a null cursor (`Cursor::null`: every statement
// succeeds and queries return no rows — these tests exercise control flow,
// not SQL; anything needing a real database is not covered).
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// The extension is a pure `_inherit = 'account.tax'`.
    #[test]
    fn test_meta_is_a_pure_extension() {
        let def = AccountTaxPart5;
        assert_eq!(def.module(), "account");
        let meta = def.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["account.tax".to_string()]);
    }

    /// The range 4541-5240 declares no field.
    #[test]
    fn test_no_fields_in_the_range() {
        assert!(AccountTaxPart5.fields().is_empty());
    }

    /// The methods, in the Python file order (account_tax.py:4542-5160).
    #[test]
    fn test_methods_are_all_registered_in_python_order() {
        let names: Vec<&str> = AccountTaxPart5.methods().iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_get_price_unit_without_tax",
                "_get_discount_amount_without_tax",
                "_add_and_round_raw_gross_total_excluded_and_discount",
                "_round_raw_gross_total_excluded_and_discount",
                "_round_raw_tax_amounts",
                "flatten_taxes_hierarchy",
                "get_tax_tags",
                "compute_all",
                "_filter_taxes_by_company",
                "_fix_tax_included_price",
                "_fix_tax_included_price_company",
                "_get_description_plaintext",
                "unlink_except_tax_used",
                "_import_retrieve_tax_from_account_default_tax",
                "_import_retrieve_tax_from_predicted_tax",
                "_import_retrieve_tax_from_price_include_exclude",
                "_import_retrieve_tax_from_fixed_allowance_charge",
                "_import_retrieve_tax",
            ]
        );
    }

    /// The `@api.model` / `@api.ondelete` decorations of the range.
    #[test]
    fn test_method_decorations() {
        let methods = AccountTaxPart5.methods();
        let flags_of = |name: &str| {
            methods
                .iter()
                .find(|m| m.name == name)
                .unwrap_or_else(|| panic!("{name} must be registered"))
                .flags
                .clone()
        };
        for name in [
            "_get_price_unit_without_tax",
            "_get_discount_amount_without_tax",
            "_add_and_round_raw_gross_total_excluded_and_discount",
            "_round_raw_gross_total_excluded_and_discount",
            "_round_raw_tax_amounts",
            "_fix_tax_included_price",
            "_fix_tax_included_price_company",
            "_import_retrieve_tax_from_account_default_tax",
            "_import_retrieve_tax_from_predicted_tax",
            "_import_retrieve_tax_from_price_include_exclude",
            "_import_retrieve_tax_from_fixed_allowance_charge",
            "_import_retrieve_tax",
        ] {
            assert!(flags_of(name).model, "{name} must be @api.model");
        }
        // `@api.ondelete(at_uninstall=False)`
        assert_eq!(flags_of("unlink_except_tax_used").ondelete.map(|flag| flag.at_uninstall), Some(false));
        // plain methods
        for name in ["flatten_taxes_hierarchy", "get_tax_tags", "compute_all", "_filter_taxes_by_company", "_get_description_plaintext"] {
            assert!(!flags_of(name).model, "{name} must not be @api.model");
        }
    }

    /// `defs()` lists the extension first, then the repartition line class.
    #[test]
    fn test_defs_lists_the_classes_in_python_order() {
        let defs = defs();
        let names: Vec<Option<String>> = defs.iter().map(|def| def.meta().name.clone()).collect();
        assert_eq!(
            names,
            vec![None, Some("account.tax.repartition.line".to_string())],
        );
    }

    /// `py_round3` is Python 3's builtin `round` (ties to the even
    /// neighbour), not the odoo_tools Python 2 shim.
    #[test]
    fn test_py_round3_is_half_even() {
        assert_eq!(py_round3(0.5), 0.0);
        assert_eq!(py_round3(1.5), 2.0);
        assert_eq!(py_round3(2.5), 2.0);
        assert_eq!(py_round3(-0.5), -0.0);
        assert_eq!(py_round3(0.4), 0.0);
        assert_eq!(py_round3(0.6), 1.0);
        assert_ne!(py_round3(0.5), odoo_tools::float_utils::round(0.5));
    }

    /// `dumps_sorted_ascii` matches Python's
    /// `json.dumps(..., sort_keys=True, ensure_ascii=True)`.
    #[test]
    fn test_dumps_sorted_ascii_matches_json_dumps() {
        let object = vals! {"b": 1, "a": "é"};
        assert_eq!(dumps_sorted_ascii(&Value::Object(object)), r#"{"a":"\u00e9","b":1}"#);
    }

    /// The rounding wrappers are the `tools.misc` functions.
    #[test]
    fn test_rounding_helpers_match_float_utils() {
        assert_eq!(round_digits(2.675, 2).unwrap(), 2.68);
        assert_eq!(round_precision(1.3, 0.5).unwrap(), 1.5);
        assert!(is_zero_digits(0.0001, 2).unwrap());
        assert!(!is_zero_digits(0.01, 2).unwrap());
    }

    /// `pair_items` reads the `(base_line, values)` pairs the aggregation
    /// carries (both list and tuple encodings).
    #[test]
    fn test_pair_items() {
        let pairs = v!([v!([1, 2]), v!([3, 4])]);
        assert_eq!(
            pair_items(&pairs, "pairs").unwrap(),
            vec![(Value::from(1), Value::from(2)), (Value::from(3), Value::from(4))],
        );
        let tuple_pairs = Value::from_vec(vec![
            Value::Tuple(vec![Value::from(1), Value::from(2)]),
            Value::Tuple(vec![Value::from(3), Value::from(4)]),
        ]);
        assert_eq!(
            pair_items(&tuple_pairs, "pairs").unwrap(),
            vec![(Value::from(1), Value::from(2)), (Value::from(3), Value::from(4))],
        );
        assert!(pair_items(&v!(1), "pairs").is_err());
    }
}
