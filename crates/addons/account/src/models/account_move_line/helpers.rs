//! Shared helpers of the `account.move.line` ported by this unit
//! (`odoo/addons/account/models/account_move_line.py` L1-1462).

use odoo::prelude::*;

use odoo_orm::identifiers::Id;
use odoo_orm::prelude::*;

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

/// The ids of a recordset as the `Value` a dynamic call carries (a recordset
/// cannot travel through `call`, contract §14). An empty recordset gives
/// `False`, like a falsy Python recordset; a not-yet-saved record is an error.
pub(crate) fn rec_ids_value(recs: &Records) -> OdooResult<Value> {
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
pub(crate) fn call_value(ret: Ret) -> Value {
    match ret {
        Ret::Value(value) => value,
        Ret::None => Value::Bool(false),
        Ret::Records(recs) => rec_ids_value(&recs).unwrap_or(Value::Bool(false)),
    }
}

/// The recordset of a dynamic-call result that carries one. A value result is
/// read back as ids on ``model`` (the RPC shape of a recordset).
pub(crate) fn call_recs(ret: Ret, model: &Records) -> Records {
    match ret {
        Ret::Records(recs) => recs,
        Ret::None => model.browse(()),
        Ret::Value(value) => model.browse(ids_of_value(&value)),
    }
}

/// Python `.ids`: the database ids of a recordset, possibly empty (new ids
/// are skipped; the callers pass saved recordsets, as Python does).
pub(crate) fn ids_list_value_of(recs: &Records) -> Vec<Value> {
    recs.ids()
        .iter()
        .filter_map(|id| id.as_i64().map(Value::Int))
        .collect()
}

/// `rec._origin.id`: the database id of a saved record, or the origin id of a
/// record under construction (`NewId.origin`); `None` when there is neither.
pub(crate) fn origin_id_of(recs: &Records) -> Option<i64> {
    match recs.ids().first() {
        Some(Id::Db(id)) => Some(*id),
        Some(Id::New(new_id)) => new_id.origin(),
        None => None,
    }
}

/// The id of a many2one as the `Value` a `create`/`write` vals dict carries
/// (Python `.id`: `False` when the recordset is empty).
pub(crate) fn m2o_id_value(recs: &Records) -> Value {
    match recs.ids().first() {
        Some(id) => id.to_value(),
        None => Value::Bool(false),
    }
}

/// `move.is_sale_document(include_receipts)` through the dynamic dispatch (the
/// Python method is defined after line 1462, in the sibling units).
pub(crate) async fn is_sale_document(mv: &Records, include_receipts: bool) -> OdooResult<bool> {
    let ret = mv
        .call("is_sale_document", &[Value::from(include_receipts)], &Object::new())
        .await?;
    Ok(call_value(ret).is_truthy())
}

/// `move.is_purchase_document(include_receipts)` through the dynamic dispatch
/// (the Python method is defined after line 1462, in the sibling units).
pub(crate) async fn is_purchase_document(mv: &Records, include_receipts: bool) -> OdooResult<bool> {
    let ret = mv
        .call(
            "is_purchase_document",
            &[Value::from(include_receipts)],
            &Object::new(),
        )
        .await?;
    Ok(call_value(ret).is_truthy())
}

/// `move.is_invoice(include_receipts=False)` through the dynamic dispatch
/// (the Python method is defined after line 1462, in the sibling units).
pub(crate) async fn is_invoice(mv: &Records, include_receipts: bool) -> OdooResult<bool> {
    let ret = mv
        .call("is_invoice", &[Value::from(include_receipts)], &Object::new())
        .await?;
    Ok(call_value(ret).is_truthy())
}
