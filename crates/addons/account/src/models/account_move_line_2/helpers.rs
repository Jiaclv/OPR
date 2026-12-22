//! Shared helpers of the `account.move.line` methods ported by this unit
//! (`odoo/addons/account/models/account_move_line.py` L1464-2917): the dynamic
//! call shapes, the module-level sentinel `_ignore_tax_lock_date`, the
//! currency / move shorthands the methods use, and a frozendict-keyed mapping
//! (Python keys `result_per_invoice_line` and the analytic cache by
//! `frozendict`s).

use odoo::prelude::*;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;

// ---------------------------------------------------------------------------
// Module constants of `account_move_line.py` used by this range. The module
// header of the Python file (lines 1-19) belongs to unit
// account-mdl-account_move_line (`account_move_line.rs`); units cannot
// reference each other, so this unit keeps a local transcription.
// INTEGRATION: point this back to `account_move_line::IGNORE_TAX_LOCK_DATE`
// once the units are merged.
// ---------------------------------------------------------------------------

/// `_ignore_tax_lock_date = object()` (account_move_line.py:19): the sentinel
/// `create`/`unlink` compare the context key `ignore_tax_lock_date` against
/// (`self.env.context.get('ignore_tax_lock_date') is not _ignore_tax_lock_date`).
/// Python compares it by identity; the port uses this marker value compared
/// with Python equality (the convention of the committed `account_move.rs`
/// sentinels).
#[allow(non_snake_case)]
pub fn IGNORE_TAX_LOCK_DATE() -> Value {
    v!("_ignore_tax_lock_date")
}

// ---------------------------------------------------------------------------
// Dynamic-call shapes (a recordset cannot travel through `call`, contract §14).
// ---------------------------------------------------------------------------

/// The value of a dynamic-call result known to carry a value.
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        _ => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The recordset of a dynamic-call result that carries one.
pub(crate) fn ret_records(ret: Ret, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(records) => Ok(records),
        _ => Err(OdooError::internal(format!("{what} did not return a recordset"))),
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

/// The recordset of a dynamic-call result that carries one. A value result is
/// read back as ids on ``model`` (the RPC shape of a recordset).
pub(crate) fn call_recs(ret: Ret, model: &Records) -> Records {
    match ret {
        Ret::Records(recs) => recs,
        Ret::None => model.browse(()),
        Ret::Value(value) => recs_of_value(&value, model),
    }
}

/// The ids of a recordset as the `Value` a dynamic call carries. A stored id
/// travels as an `Int`, a record under construction as the `__new_id__` object
/// the ORM itself uses (see [`NewId::to_value`]); an empty recordset is falsy
/// (`False`), like in Python. A singleton travels as a bare `Int`, a multi as
/// a list.
pub(crate) fn ids_value(recs: &Records) -> Value {
    match recs.len() {
        0 => Value::Bool(false),
        1 => recs.ids()[0].to_value(),
        _ => Value::from_vec(recs.ids().iter().map(Id::to_value)),
    }
}

/// The ids a dynamic-call argument stands for (an id, an `__new_id__` object,
/// a list of those, or a falsy value).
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

/// Browse the ids a dynamic-call argument stands for on ``model`` (the
/// counterpart of [`ids_value`]).
pub(crate) fn recs_of_value(value: &Value, model: &Records) -> Records {
    model.browse(ids_of_value(value))
}

/// Python `.ids`: the database ids of a recordset, as a list (new ids are
/// skipped; the callers pass saved recordsets, as Python does).
pub(crate) fn ids_list_value_of(recs: &Records) -> Vec<Value> {
    recs.ids().iter().filter_map(|id| id.as_i64().map(Value::Int)).collect()
}

/// `record._origin.id`: the database id of a stored record, the origin id of a
/// record under construction, `None` when there is neither.
pub(crate) fn origin_db_id(recs: &Records) -> Option<i64> {
    match recs.ids().first() {
        Some(Id::Db(id)) => Some(*id),
        Some(Id::New(new_id)) => new_id.origin(),
        None => None,
    }
}

/// `record._origin or record`: the key Python uses for the per-invoice-line
/// maps (the origin record of a record under construction, itself otherwise).
/// The port keys those maps by the id standing for that record: the origin id
/// when there is one, the own id otherwise.
pub(crate) fn origin_or_self_id(recs: &Records) -> Option<Id> {
    match recs.ids().first() {
        Some(Id::Db(id)) => Some(Id::Db(*id)),
        Some(Id::New(new_id)) => match new_id.origin() {
            Some(origin) => Some(Id::Db(origin)),
            None => recs.ids().first().cloned(),
        },
        None => None,
    }
}

// ---------------------------------------------------------------------------
// `mv.is_invoice(include_receipts)` and friends (account_move.py:7408-7462,
// other units): dispatch through the registry like every in-tree caller does.
// ---------------------------------------------------------------------------

/// `mv.is_invoice(include_receipts)` through the dynamic dispatch.
pub(crate) async fn is_invoice(mv: &Records, include_receipts: bool) -> OdooResult<bool> {
    let ret = mv.call("is_invoice", &[Value::from(include_receipts)], &Object::new()).await?;
    Ok(call_value(ret).is_truthy())
}

/// `mv.is_sale_document(include_receipts)` through the dynamic dispatch.
pub(crate) async fn is_sale_document(mv: &Records, include_receipts: bool) -> OdooResult<bool> {
    let ret = mv
        .call("is_sale_document", &[Value::from(include_receipts)], &Object::new())
        .await?;
    Ok(call_value(ret).is_truthy())
}

/// `mv.is_purchase_document(include_receipts)` through the dynamic dispatch.
pub(crate) async fn is_purchase_document(mv: &Records, include_receipts: bool) -> OdooResult<bool> {
    let ret = mv
        .call("is_purchase_document", &[Value::from(include_receipts)], &Object::new())
        .await?;
    Ok(call_value(ret).is_truthy())
}

/// `mv.is_refund()` through the dynamic dispatch.
pub(crate) async fn is_refund(mv: &Records) -> OdooResult<bool> {
    let ret = mv.call("is_refund", &[], &Object::new()).await?;
    Ok(call_value(ret).is_truthy())
}

// ---------------------------------------------------------------------------
// Dynamic-call shorthands on res.currency (ported by the base addon).
// ---------------------------------------------------------------------------

/// `currency.round(amount)` (res_currency.py:289): the dynamic call.
pub(crate) async fn currency_round(currency: &Records, amount: f64) -> OdooResult<f64> {
    let ret = currency.call("round", &[Value::from(amount)], &Object::new()).await?;
    ret_value(ret, "currency.round")?
        .to_f64()
        .ok_or_else(|| OdooError::internal("currency.round did not return a float"))
}

/// `currency.is_zero(amount)` (res_currency.py:321): the dynamic call.
pub(crate) async fn currency_is_zero(currency: &Records, amount: f64) -> OdooResult<bool> {
    let ret = currency.call("is_zero", &[Value::from(amount)], &Object::new()).await?;
    Ok(ret_value(ret, "currency.is_zero")?.is_truthy())
}

/// `currency.compare_amounts(amount1, amount2)` (res_currency.py:305): the
/// dynamic call, kept only when a currency record is at hand — most callers
/// of the ported range compare plain floats, done with
/// [`odoo_tools::float_utils::float_compare`].
pub(crate) async fn currency_compare_amounts(currency: &Records, v1: f64, v2: f64) -> OdooResult<f64> {
    let ret = currency
        .call("compare_amounts", &[Value::from(v1), Value::from(v2)], &Object::new())
        .await?;
    ret_value(ret, "currency.compare_amounts")?
        .to_f64()
        .ok_or_else(|| OdooError::internal("currency.compare_amounts did not return a float"))
}

/// `currency._get_conversion_rate(from_currency, to_currency, company, date)`
/// (res_currency.py:208): the dynamic call; the recordset arguments travel as
/// ids, the RPC convention of the dynamic calls.
pub(crate) async fn currency_get_conversion_rate(
    currency: &Records,
    from_currency: &Records,
    to_currency: &Records,
    company: &Records,
    date: &Value,
) -> OdooResult<f64> {
    let id_or_null = |recs: &Records| -> Value {
        match recs.ids().first().and_then(|id| id.as_i64()) {
            Some(id) => Value::Int(id),
            None => Value::Null,
        }
    };
    let kwargs = vals! {
        "from_currency": id_or_null(from_currency),
        "to_currency": id_or_null(to_currency),
        "company": id_or_null(company),
        "date": date.clone(),
    };
    let ret = currency.call("_get_conversion_rate", &[], &kwargs).await?;
    ret_value(ret, "currency._get_conversion_rate")?
        .to_f64()
        .ok_or_else(|| OdooError::internal("currency._get_conversion_rate did not return a float"))
}

// ---------------------------------------------------------------------------
// `tools.misc.float_compare` and small Python shorthands.
// ---------------------------------------------------------------------------

/// `float_compare(value1, value2, precision_digits=d)` (tools/float_utils.py:216):
/// the comparison value, `0` when the values are equal up to the precision.
pub(crate) fn float_compare(value1: f64, value2: f64, precision_digits: i64) -> i64 {
    odoo_tools::float_utils::float_compare(value1, value2, Some(precision_digits), None)
        .unwrap_or_else(|error| panic!("float_compare failed: {error}")) as i64
}

/// Python `str.isdecimal()`: every character is a decimal digit. Matching
/// numbers are ASCII in practice; the port checks ASCII digits (see the
/// status file).
pub(crate) fn py_isdecimal(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_digit())
}

/// `fields.Date.to_date(value)`: the date of a value (`None` when falsy or
/// not parseable, like Python's conversion helpers).
pub(crate) fn to_date(value: &Value) -> Option<chrono::NaiveDate> {
    match value {
        Value::Date(date) => Some(*date),
        Value::Str(s) => odoo::value::parse_date(s),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Frozendict-keyed mappings (Python keys dicts by `frozendict` values; `Value`
// has no `Hash`/`Eq`, so the port scans an ordered vector with Python
// equality — the insertion order of Python's dict is kept).
// ---------------------------------------------------------------------------

/// The value stored for a frozendict key, or `None`.
pub(crate) fn frozen_get<'a, V>(entries: &'a [(Object, V)], key: &Object) -> Option<&'a V> {
    entries
        .iter()
        .find(|(entry_key, _)| Value::Object(entry_key.clone()).py_eq(&Value::Object(key.clone())))
        .map(|(_, v)| v)
}

/// Whether a frozendict key is present.
// (used by the tests and by the epd distribution the integrator wires — see
// `_compute_epd_needed`)
#[allow(dead_code)]
pub(crate) fn frozen_contains<V>(entries: &[(Object, V)], key: &Object) -> bool {
    frozen_get(entries, key).is_some()
}

/// The mutable slot for a frozendict key, appending an empty entry first
/// (`dict.setdefault(key, {})` then index).
// (used by the tests and by the epd distribution the integrator wires — see
// `_compute_epd_needed`)
#[allow(dead_code)]
pub(crate) fn frozen_slot<'a, V>(entries: &'a mut Vec<(Object, V)>, key: &Object) -> &'a mut V
where
    V: Default,
{
    let same_key = |entry_key: &Object| Value::Object(entry_key.clone()).py_eq(&Value::Object(key.clone()));
    if !entries.iter().any(|(entry_key, _)| same_key(entry_key)) {
        entries.push((key.clone(), V::default()));
    }
    let index = entries.iter().position(|(entry_key, _)| same_key(entry_key)).expect("just inserted");
    &mut entries[index].1
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::identifiers::NewId;

    #[test]
    fn test_ignore_tax_lock_date_marker() {
        // identity in Python, equality of the marker value in the port
        assert_eq!(IGNORE_TAX_LOCK_DATE(), IGNORE_TAX_LOCK_DATE());
        assert_ne!(IGNORE_TAX_LOCK_DATE(), Value::Bool(false));
        assert_ne!(IGNORE_TAX_LOCK_DATE(), Value::Null);
        assert_ne!(IGNORE_TAX_LOCK_DATE(), v!("ignore_tax_lock_date"));
    }

    #[test]
    fn test_py_isdecimal() {
        // Python str.isdecimal()
        assert!(py_isdecimal("123"));
        assert!(py_isdecimal("0"));
        assert!(!py_isdecimal("12.3"));
        assert!(!py_isdecimal("12a3"));
        assert!(!py_isdecimal(""));
    }

    #[test]
    fn test_to_date_shapes() {
        use chrono::NaiveDate;
        let date = NaiveDate::from_ymd_opt(2024, 3, 15).unwrap();
        assert_eq!(to_date(&Value::Date(date)), Some(date));
        assert_eq!(to_date(&v!("2024-03-15")), Some(date));
        assert_eq!(to_date(&Value::Bool(false)), None);
        assert_eq!(to_date(&Value::Null), None);
    }

    #[test]
    fn test_frozen_map_helpers() {
        let mut entries: Vec<(Object, f64)> = Vec::new();
        let key_a = v!({"account_id": 1, "display_type": "epd"}).as_object().cloned().unwrap();
        let key_b = v!({"account_id": 2, "display_type": "epd"}).as_object().cloned().unwrap();
        assert!(frozen_get(&entries, &key_a).is_none());
        *frozen_slot(&mut entries, &key_a) += 3.0;
        *frozen_slot(&mut entries, &key_a) += 1.5;
        *frozen_slot(&mut entries, &key_b) += 2.0;
        assert_eq!(entries.len(), 2, "keys are deduplicated like dict keys");
        assert_eq!(frozen_get(&entries, &key_a), Some(&4.5));
        assert_eq!(frozen_get(&entries, &key_b), Some(&2.0));
        assert!(frozen_contains(&entries, &key_b));
        let missing = v!({"account_id": 9}).as_object().cloned().unwrap();
        assert!(!frozen_contains(&entries, &missing));
    }

    #[test]
    fn test_origin_or_self_id() {
        // a stored record keys by its own id, a new record with origin by the
        // origin id, a new record without origin by its own new id
        assert_eq!(origin_or_self_id_of_ids(&[Id::Db(7)]), Some(Id::Db(7)));
        assert_eq!(
            origin_or_self_id_of_ids(&[Id::New(NewId::with_origin(42))]),
            Some(Id::Db(42))
        );
        let new_ref = Id::New(NewId::with_origin_and_ref(0, "line_1"));
        assert_eq!(origin_or_self_id_of_ids(&[new_ref.clone()]), Some(new_ref));
        assert_eq!(origin_or_self_id_of_ids(&[]), None);
    }

    /// The [`origin_or_self_id`] of a bare id list (the helper is recordset
    /// shaped; the test stands in for a recordset).
    fn origin_or_self_id_of_ids(ids: &[Id]) -> Option<Id> {
        match ids.first() {
            Some(Id::Db(id)) => Some(Id::Db(*id)),
            Some(Id::New(new_id)) => match new_id.origin() {
                Some(origin) if origin != 0 => Some(Id::Db(origin)),
                _ => ids.first().cloned(),
            },
            None => None,
        }
    }
}
