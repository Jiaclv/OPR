//! Helpers shared by the submodules of the `product.template` port (unit
//! product-mdl-product_template): the `Value`-boundary plumbing of the dynamic
//! calls (a recordset travels as ids, contract §13) and the small conversions
//! the Python code does inline.

use odoo::prelude::*;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;

/// `int(id)`: the database id of a saved record (an unsaved record is an
/// internal error, like passing a `NewId` through the SQL/RPC layer).
pub(crate) fn db_id(id: &Id) -> OdooResult<i64> {
    id.as_i64()
        .ok_or_else(|| OdooError::internal(format!("cannot use the new id {id:?} as an int")))
}

/// The record ids a dynamic-call value stands for (an id, a list of ids or a
/// falsy value).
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

/// The ids of a recordset as the `Value` a dynamic call carries (an empty
/// recordset gives `False`, like a falsy Python recordset).
pub(crate) fn rec_ids_value(recs: &Records) -> OdooResult<Value> {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        ids.push(Value::Int(db_id(id)?));
    }
    if ids.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::from_vec(ids))
}

/// The id of a many2one target as the `Value` a `set`/vals dict carries
/// (`False` for an empty recordset, like `record.id` in Python).
pub(crate) fn id_or_false(recs: &Records) -> OdooResult<Value> {
    match recs.ids().first() {
        Some(id) => Ok(Value::Int(db_id(id)?)),
        None => Ok(Value::Bool(false)),
    }
}

/// The ids of a many2many/x2many recordset as the `Value` a vals dict carries
/// (a list of ids, `[]` for the empty recordset).
pub(crate) fn ids_list(recs: &Records) -> OdooResult<Value> {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        ids.push(Value::Int(db_id(id)?));
    }
    Ok(Value::from_vec(ids))
}

/// The `Value` of a `Ret` known to carry one (`Ret::None` reads as the falsy
/// `False`; a recordset result reads as its ids — a `Records` cannot be
/// stored in a `Value`, contract §14).
pub(crate) fn into_value(ret: Ret) -> Value {
    match ret {
        Ret::Value(value) => value,
        Ret::None => Value::Bool(false),
        Ret::Records(recs) => rec_ids_value(&recs).unwrap_or(Value::Bool(false)),
    }
}

/// The `Value` a dynamic call returned, when it must carry one.
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The recordset a `Ret` is known to carry (`Ret::None` reads as the empty
/// recordset of ``model``, like a falsy Python recordset).
pub(crate) fn ret_records(ret: Ret, model: &Records, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        Ret::None => Ok(model.browse(())),
        Ret::Value(_) => Err(OdooError::internal(format!("{what} did not return a recordset"))),
    }
}

/// The dict a dynamic call returned.
pub(crate) fn ret_object(ret: Ret, what: &str) -> OdooResult<Object> {
    match ret {
        Ret::Value(value) => value
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal(format!("{what} did not return a dict"))),
        _ => Err(OdooError::internal(format!("{what} did not return a dict"))),
    }
}

/// The key of a record id in a `{record: value}` dict that crosses a dynamic
/// call (`str(record.id)` — a JSON object cannot carry int keys).
pub(crate) fn res_id_key(id: &Id) -> OdooResult<String> {
    Ok(db_id(id)?.to_string())
}

/// The ids of a many2one `Value` as `Vec<i64>` (the single id, the list of
/// ids, or nothing for a falsy value) — Python's `browse(value)` accepts an
/// int or a list of ints.
pub(crate) fn int_ids_of_value(value: &Value) -> Vec<i64> {
    let mut ids = Vec::new();
    if let Some(id) = value.as_i64() {
        ids.push(id);
    } else if let Some(items) = value.as_slice() {
        ids.extend(items.iter().filter_map(Value::as_i64));
    }
    ids
}

/// The boolean of a `Ret` known to be truthy/falsy (`Ret::None` is falsy).
pub(crate) fn ret_bool(ret: Ret, what: &str) -> OdooResult<bool> {
    Ok(ret_value(ret, what)?.is_truthy())
}
