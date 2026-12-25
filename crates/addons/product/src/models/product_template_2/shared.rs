//! Helpers shared by the submodules of the `product.template` methods part 2
//! (unit product-mdl-product_template_2): the `Value`-boundary plumbing of
//! the dynamic calls (a recordset travels as ids, contract §13) and the small
//! conversions the Python code does inline. Local copies of the helpers of
//! the `product_template.rs` unit, which this unit cannot reference.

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

/// The id of a many2one target as the `Value` a dict result carries (`False`
/// for an empty recordset, like `record.id` in Python).
pub(crate) fn id_or_false(recs: &Records) -> OdooResult<Value> {
    match recs.ids().first() {
        Some(id) => Ok(Value::Int(db_id(id)?)),
        None => Ok(Value::Bool(false)),
    }
}

/// The `Value` a dynamic call returned, when it must carry one (`Ret::None`
/// reads as the falsy `False`).
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The `Value` of a `Ret` whose recordset result crosses as its ids (contract
/// §13: a `Value` cannot carry a `Records`; an empty recordset gives `False`).
pub(crate) fn ret_value_or_ids(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Records(recs) => rec_ids_value(&recs),
        other => ret_value(other, what),
    }
}

/// The recordset a dynamic call returned (`Ret::None` reads as the empty
/// recordset of ``model``, like a falsy Python recordset).
pub(crate) fn ret_records(ret: Ret, model: &Records, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        Ret::None => Ok(model.browse(())),
        Ret::Value(_) => Err(OdooError::internal(format!("{what} did not return a recordset"))),
    }
}

/// The boolean of a dynamic call result known to be truthy/falsy
/// (`Ret::None` is falsy).
pub(crate) fn ret_bool(ret: Ret, what: &str) -> OdooResult<bool> {
    Ok(ret_value(ret, what)?.is_truthy())
}

/// The `{ptav_id: [excluded ids]}` dict of `_get_own_attribute_exclusions`
/// as it crosses the dynamic call: a dict keyed by the decimal string of the
/// ptav id. The port keeps it as ordered `(id, ids)` pairs (a Python dict
/// preserves its insertion order).
pub(crate) fn exclusion_pairs_from_value(value: &Value) -> OdooResult<Vec<(i64, Vec<i64>)>> {
    let object = value
        .as_object()
        .ok_or_else(|| OdooError::internal("the exclusions must be a dict keyed by ptav id"))?;
    let mut pairs = Vec::with_capacity(object.len());
    for (key, list) in object {
        let key_id: i64 = key
            .parse()
            .map_err(|_| OdooError::internal(format!("invalid exclusion key {key:?} (a ptav id)")))?;
        let ids = list
            .as_slice()
            .map(|items| items.iter().filter_map(Value::as_i64).collect::<Vec<_>>())
            .unwrap_or_default();
        pairs.push((key_id, ids));
    }
    Ok(pairs)
}

/// The excluded ids of one ptav (`all_exclusions[current_ptav]`): Python
/// raises `KeyError` on a ptav missing from the dict; the port raises the
/// equivalent internal error.
pub(crate) fn exclusions_of(pairs: &[(i64, Vec<i64>)], ptav_id: i64) -> OdooResult<&[i64]> {
    pairs
        .iter()
        .find(|(key, _)| *key == ptav_id)
        .map(|(_, ids)| ids.as_slice())
        .ok_or_else(|| {
            OdooError::internal(format!(
                "ptav {ptav_id} is missing from the attribute exclusions"
            ))
        })
}
