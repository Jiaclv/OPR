//! Port of `odoo/addons/mail/models/discuss: res_partner.py (214),
//! res_users.py (80), res_users_settings.py (67) and
//! res_users_settings_volumes.py (55)` (unit mail-mdl-discuss_res_partner):
//! the discuss extensions of `res.partner` and `res.users`, and the
//! `res.users.settings` / `res.users.settings.volumes` redefinitions of the
//! mail addon — [`res_partner::ResPartner`], [`res_users::ResUsers`],
//! [`res_users_settings::ResUsersSettings`] and
//! [`res_users_settings_volumes::ResUsersSettingsVolumes`].
//!
//! The method bodies live in the submodules next to this file, one per
//! Python file. They carry explicit `#[path]` attributes: the unit crate
//! includes this file through a `#[path]` on `mod discuss_res_partner`,
//! which makes implicit submodule resolution look next to the including file
//! instead of next to this one (same convention as `mail_activity_mixin.rs`).

#[path = "discuss_res_partner/res_partner.rs"]
pub mod res_partner;
#[path = "discuss_res_partner/res_users.rs"]
pub mod res_users;
#[path = "discuss_res_partner/res_users_settings.rs"]
pub mod res_users_settings;
#[path = "discuss_res_partner/res_users_settings_volumes.rs"]
pub mod res_users_settings_volumes;

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::prelude::*;

// ---------------------------------------------------------------------------
// Shared helpers: the dynamic-call plumbing (a recordset travels through a
// dynamic call as its ids, contract §13; the receiver browses them on the
// model it knows).
// ---------------------------------------------------------------------------

/// `int(id)`: the database id of a saved record (an unsaved record is an
/// internal error, like passing a `NewId` through the SQL/RPC layer).
pub(crate) fn db_id(id: &Id) -> OdooResult<i64> {
    id.as_i64()
        .ok_or_else(|| OdooError::internal(format!("cannot use the new id {id:?} as an int")))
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

/// The recordset a `Ret` is known to carry (`Ret::None` reads as the empty
/// recordset of ``model``, like a falsy Python recordset).
pub(crate) fn ret_records(ret: Ret, model: &Records, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        Ret::None => Ok(model.browse(())),
        Ret::Value(_) => Err(OdooError::internal(format!("{what} did not return a recordset"))),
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

/// `record.id`: the id as the `Value` a domain leaf or a vals dict carries
/// (`None` for an empty recordset, like Python's falsy `record.id`).
pub(crate) fn id_or_null(recs: &Records) -> OdooResult<Value> {
    if recs.is_empty() {
        return Ok(Value::Null);
    }
    Ok(Value::Int(db_id(&recs.id()?)?))
}

/// The ids of a recordset as the list of int `Value`s a domain leaf or an SQL
/// parameter carries.
pub(crate) fn ids_value_list(recs: &Records) -> OdooResult<Vec<Value>> {
    Ok(recs.int_ids()?.into_iter().map(Value::Int).collect())
}

/// The legacy domain value of a [`odoo_orm::domains::Domain`]: the shape a
/// search method returns through a dynamic call (`Domain.iter_legacy()`).
pub(crate) fn domain_value(domain: &odoo_orm::domains::Domain) -> Value {
    Value::from_vec(domain.iter_legacy())
}

/// The classes of this unit, in the order of the Python files, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(res_partner::ResPartner),
        Arc::new(res_users::ResUsers),
        Arc::new(res_users_settings::ResUsersSettings),
        Arc::new(res_users_settings_volumes::ResUsersSettingsVolumes),
    ]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_defs_lists_the_four_models_in_python_order() {
        let defs = defs();
        let names: Vec<Option<String>> = defs.iter().map(|def| def.meta().name.clone()).collect();
        // the res.partner and res.users discuss extensions have no _name; the
        // two settings models redefine their model (the `_name = _inherit`
        // case)
        assert_eq!(
            names,
            vec![
                None,
                None,
                Some("res.users.settings".to_string()),
                Some("res.users.settings.volumes".to_string()),
            ]
        );
    }
}
