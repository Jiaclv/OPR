//! Port of `odoo/addons/mail/models: res_role.py (54), res_users.py (723),
//! template_reset_mixin.py (101), update.py (122), discuss/bus.py (17),
//! discuss/bus_listener_mixin.py (36), discuss/bus_sync_mixin.py (48),
//! discuss/discuss_call_history.py (87), discuss/discuss_category.py (48)`
//! (unit mail-mdl-res_role).
//!
//! Nine Python files, nine classes:
//! - `ResRole` (`res_role.py:7`, `res.role`) — [`role::ResRole`];
//! - `ResUsers` (`res_users.py:15`, the mail extension of `res.users`) —
//!   [`users::ResUsers`], with the Store hooks in [`users_store`] and the mail
//!   server methods in [`users_mail_servers`];
//! - `TemplateResetMixin` (`template_reset_mixin.py:16`,
//!   `template.reset.mixin`) — [`template_reset_mixin::TemplateResetMixin`];
//! - `Publisher_WarrantyContract` (`update.py:20`,
//!   `publisher_warranty.contract`) — [`update::PublisherWarrantyContract`];
//! - `BusBus` (`discuss/bus.py:9`, the mail extension of `bus.bus`) —
//!   [`bus::BusBus`];
//! - `BusListenerMixin` (`discuss/bus_listener_mixin.py:11`, the mail
//!   extension of `bus.listener.mixin`) — [`bus_listener_mixin::BusListenerMixin`];
//! - `BusSyncMixin` (`discuss/bus_sync_mixin.py:10`, `bus.sync.mixin`) —
//!   [`bus_sync_mixin::BusSyncMixin`];
//! - `DiscussCallHistory` (`discuss/discuss_call_history.py:9`,
//!   `discuss.call.history`) — [`call_history::DiscussCallHistory`];
//! - `DiscussCategory` (`discuss/discuss_category.py:9`,
//!   `discuss.category`) — [`category::DiscussCategory`].
//!
//! The submodules carry explicit `#[path]` attributes: the unit crate includes
//! this file through a `#[path]` on `mod res_role`, which makes implicit
//! submodule resolution look next to the including file instead of next to
//! this one. With the explicit paths both the unit crate and the real crate
//! (`src/models.rs` doing a plain `pub mod res_role;`) resolve the same files.

#[path = "res_role/bus.rs"]
pub mod bus;
#[path = "res_role/bus_listener_mixin.rs"]
pub mod bus_listener_mixin;
#[path = "res_role/bus_sync_mixin.rs"]
pub mod bus_sync_mixin;
#[path = "res_role/call_history.rs"]
pub mod call_history;
#[path = "res_role/category.rs"]
pub mod category;
#[path = "res_role/role.rs"]
pub mod role;
#[path = "res_role/template_reset_mixin.rs"]
pub mod template_reset_mixin;
#[path = "res_role/update.rs"]
pub mod update;
#[path = "res_role/users.rs"]
pub mod users;
#[path = "res_role/users_activities.rs"]
pub mod users_activities;
#[path = "res_role/users_mail_servers.rs"]
pub mod users_mail_servers;
#[path = "res_role/users_store.rs"]
pub mod users_store;

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;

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

/// The ids of a recordset as the list of int `Value`s a domain leaf or an SQL
/// parameter carries (an empty recordset gives `[]`, like Python's `self.ids`).
pub(crate) fn ids_value_list(recs: &Records) -> OdooResult<Vec<Value>> {
    Ok(recs.int_ids()?.into_iter().map(Value::Int).collect())
}

/// The ids of a recordset as the `Value` a command/vals dict carries (an empty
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

/// The legacy domain value of a [`odoo_orm::domains::Domain`]: the shape a
/// search method returns through a dynamic call (`Domain.iter_legacy()`).
pub(crate) fn domain_value(domain: &odoo_orm::domains::Domain) -> Value {
    Value::from_vec(domain.iter_legacy())
}

/// `value or False`: the falsy forms normalized to `False` (Python evaluates
/// ``a or False`` before comparisons).
pub(crate) fn or_false(value: &Value) -> Value {
    if value.is_truthy() {
        value.clone()
    } else {
        Value::Bool(false)
    }
}

/// `NO_GROUP_CHANGE_LOG = object()` (`odoo/addons/base/models/res_users.py:40`):
/// the context sentinel that silences the group-change logging of `res.users`.
/// A `Value` cannot carry object identity, so the sentinel travels as this
/// string; `res.users` (base unit) must compare the context key against the
/// same constant.
pub(crate) const NO_GROUP_CHANGE_LOG: &str = "NO_GROUP_CHANGE_LOG";

/// The classes of this unit, in the order of the Python files, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(role::ResRole),
        Arc::new(users::ResUsers),
        Arc::new(template_reset_mixin::TemplateResetMixin),
        Arc::new(update::PublisherWarrantyContract),
        Arc::new(bus::BusBus),
        Arc::new(bus_listener_mixin::BusListenerMixin),
        Arc::new(bus_sync_mixin::BusSyncMixin),
        Arc::new(call_history::DiscussCallHistory),
        Arc::new(category::DiscussCategory),
    ]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_defs_lists_the_nine_models_in_python_order() {
        let defs = defs();
        let names: Vec<Option<String>> = defs.iter().map(|def| def.meta().name.clone()).collect();
        assert_eq!(
            names,
            vec![
                // res_role.py
                Some("res.role".to_string()),
                // res_users.py (`_name = "res.users"` redefined)
                Some("res.users".to_string()),
                // template_reset_mixin.py
                Some("template.reset.mixin".to_string()),
                // update.py
                Some("publisher_warranty.contract".to_string()),
                // discuss/bus.py (`_inherit = "bus.bus"` — a pure extension)
                None,
                // discuss/bus_listener_mixin.py (`_inherit = "bus.listener.mixin"`)
                None,
                // discuss/bus_sync_mixin.py
                Some("bus.sync.mixin".to_string()),
                // discuss/discuss_call_history.py
                Some("discuss.call.history".to_string()),
                // discuss/discuss_category.py
                Some("discuss.category".to_string()),
            ]
        );
    }

    #[test]
    fn test_group_change_log_sentinel_shape() {
        // The sentinel travels through a context as this exact value; the base
        // `res.users` unit compares the context key against it.
        assert_eq!(NO_GROUP_CHANGE_LOG, "NO_GROUP_CHANGE_LOG");
        let value = v!(NO_GROUP_CHANGE_LOG);
        assert_eq!(value, v!("NO_GROUP_CHANGE_LOG"));
    }
}
