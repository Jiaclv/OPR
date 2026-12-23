//! The helpers shared by the modules of unit `account-mdl-res_currency` (the
//! eight model files `res_currency.py`, `res_currency_rate_consolidation_mixin.py`,
//! `res_groups.py`, `res_partner_bank.py`, `res_users.py`, `sequence_mixin.py`,
//! `template_generic_coa.py` and `uom_uom.py`): the dynamic-call plumbing, the
//! `cr.cache` accessors (`res_currency.py` keeps its rate caches there) and the
//! date conversions of `fields.Date`.

use std::sync::Arc;

use chrono::NaiveDate;

use odoo::prelude::*;

use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;
use odoo_orm::registry::Registry;

/// `int(id)`: the database id of a saved record (an unsaved record is an
/// internal error, like passing a `NewId` through the SQL layer).
pub(crate) fn db_id(id: &Id) -> OdooResult<i64> {
    id.as_i64()
        .ok_or_else(|| OdooError::internal(format!("cannot use the new id {id:?} as an int")))
}

/// `self.ids` as the list of int `Value`s a domain leaf or an SQL parameter
/// carries.
pub(crate) fn ids_value_list(recs: &Records) -> OdooResult<Vec<Value>> {
    Ok(recs.int_ids()?.into_iter().map(Value::Int).collect())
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

/// The `Value` a dynamic call returned, when it must carry one.
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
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

/// The record ids a dynamic-call value stands for (an id, a list of ids or a
/// falsy value), for a `browse` on the comodel.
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

/// `fields.Date.to_date(value)` (`odoo/fields.py`): a falsy value gives
/// `None`, a string is parsed in the server format, a `Value::Date` is kept.
pub(crate) fn to_date(value: &Value) -> Option<NaiveDate> {
    if !value.is_truthy() {
        return None;
    }
    value.as_date()
}

/// The entry `key` of `cr.cache` as an object, inserted when missing
/// (`self.env.cr.cache.setdefault(key, {})`). The lock is held only for the
/// duration of the call.
pub(crate) fn cr_cache_object<F>(cr: &odoo::sql_db::Cursor, key: &str, body: F) -> OdooResult<Value>
where
    F: FnOnce(&mut Object) -> OdooResult<Value>,
{
    let mut cache = cr.cache.lock().unwrap_or_else(|p| p.into_inner());
    let entry = match cache.get(key) {
        Some(value @ Value::Object(_)) => value.clone(),
        _ => Value::object(),
    };
    let Value::Object(mut object) = entry else {
        return Err(OdooError::internal(format!("cr.cache[{key:?}] is not a dict")));
    };
    let result = body(&mut object)?;
    cache.insert(key.to_string(), Value::Object(object));
    Ok(result)
}

/// `self.env.cr.cache.pop(key, None)` (a no-op when the key is absent).
pub(crate) fn cr_cache_pop(cr: &odoo::sql_db::Cursor, key: &str) {
    let mut cache = cr.cache.lock().unwrap_or_else(|p| p.into_inner());
    cache.remove(key);
}

/// The model of the registry (`registry.models[model]`), for the trigger walk
/// of `sequence.mixin._set_next_sequence`.
pub(crate) fn registry_model<'a>(
    registry: &'a Arc<Registry>,
    model_name: &str,
) -> OdooResult<&'a Arc<odoo_orm::model_class::ModelClass>> {
    registry
        .models
        .get(model_name)
        .ok_or_else(|| OdooError::internal(format!("model {model_name:?} is not in the registry")))
}
