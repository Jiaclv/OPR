//! Port of `odoo/addons/mail/models` (unit mail-mdl-fetchmail): the
//! `fetchmail.server` model of `fetchmail.py` and the pure `_inherit`
//! extensions of the mail addon over the base models — `ir_access.py`,
//! `ir_action_act_window.py`, `ir_actions_server.py`, `ir_attachment.py`,
//! `ir_config_parameter.py`, `ir_cron.py`, `ir_default.py`, `ir_http.py`,
//! `ir_mail_server.py`, `ir_model.py`, `ir_model_fields.py`, `ir_qweb.py`.
//!
//! One submodule per Python file lives in the `fetchmail/` directory next to
//! this file; this entry carries the shared dynamic-call plumbing and the
//! `defs()` of the unit.

#[path = "fetchmail/fetchmail_server.rs"]
mod fetchmail_server;
#[path = "fetchmail/ir_access.rs"]
mod ir_access;
#[path = "fetchmail/ir_action_act_window.rs"]
mod ir_action_act_window;
#[path = "fetchmail/ir_actions_server.rs"]
mod ir_actions_server;
#[path = "fetchmail/ir_attachment.rs"]
mod ir_attachment;
#[path = "fetchmail/ir_config_parameter.rs"]
mod ir_config_parameter;
#[path = "fetchmail/ir_cron.rs"]
mod ir_cron;
#[path = "fetchmail/ir_default.rs"]
mod ir_default;
#[path = "fetchmail/ir_http.rs"]
mod ir_http;
#[path = "fetchmail/ir_mail_server.rs"]
mod ir_mail_server;
#[path = "fetchmail/ir_model.rs"]
mod ir_model;
#[path = "fetchmail/ir_model_fields.rs"]
mod ir_model_fields;
#[path = "fetchmail/ir_qweb.rs"]
mod ir_qweb;

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldArgs, FieldDef, TrackingSpec};
use odoo_orm::prelude::*;
use odoo_orm::registry::Registry;

// ---------------------------------------------------------------------------
// Helpers shared by the submodules: the dynamic-call plumbing (a recordset
// travels through a dynamic call as ids, contract §13).
// ---------------------------------------------------------------------------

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

/// The `Value` of a `Ret` known to carry one (`Ret::None` reads as the falsy
/// `False`; a recordset result is an internal error).
pub(crate) async fn call_value(recs: &Records, method: &str, args: &[Value], kwargs: &Object) -> OdooResult<Value> {
    match recs.call(method, args, kwargs).await? {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!(
            "{}.{method} returned a recordset where a value was expected",
            recs.model_name(),
        ))),
    }
}

/// `fields.X(tracking=True)`: a redeclaration of an inherited field that only
/// adds tracking. The port resets the type-specific slots (the Python
/// redeclaration passes none of them), so the composed field keeps the
/// inherited ones — the merge of the registry is slot by slot.
pub(crate) fn tracked(mut field: FieldDef) -> FieldDef {
    field.args = FieldArgs::None;
    field.tracking = Some(TrackingSpec::Tracked);
    field
}

/// `issubclass(registry[model_name], registry[ancestor])`: whether the model
/// inherits (directly or not) from ``ancestor``, itself included.
pub(crate) fn registry_is_descendant(
    registry: &Registry,
    model_name: &str,
    ancestor: &str,
) -> OdooResult<bool> {
    if model_name == ancestor {
        return Ok(true);
    }
    let descendants = registry.descendants(&[ancestor.to_string()], &["_inherit"])?;
    Ok(descendants.iter().any(|name| name == model_name))
}

/// The classes of this unit, in the order of the Python files, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(fetchmail_server::FetchmailServer),
        Arc::new(ir_access::IrAccess),
        Arc::new(ir_action_act_window::IrActionsActWindowView),
        Arc::new(ir_actions_server::IrActionsServer),
        Arc::new(ir_attachment::IrAttachment),
        Arc::new(ir_config_parameter::IrConfigParameter),
        Arc::new(ir_cron::IrCron),
        Arc::new(ir_default::IrDefault),
        Arc::new(ir_http::IrHttp),
        Arc::new(ir_mail_server::IrMailServer),
        Arc::new(ir_model::IrModel),
        Arc::new(ir_model_fields::IrModelFields),
        Arc::new(ir_qweb::IrQweb),
    ]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_defs_lists_the_classes_in_python_order() {
        let defs = defs();
        let names: Vec<Option<String>> = defs.iter().map(|def| def.meta().name.clone()).collect();
        assert_eq!(
            names,
            vec![
                Some("fetchmail.server".to_string()),
                Some("ir.access".to_string()),
                None, // ir.actions.act_window.view: pure extension
                Some("ir.actions.server".to_string()),
                None, // ir.attachment: pure extension
                None, // ir.config_parameter: pure extension
                Some("ir.cron".to_string()),
                None, // ir.default: pure extension
                None, // ir.http: pure extension
                None, // ir.mail_server: pure extension
                None, // ir.model: pure extension
                None, // ir.model.fields: pure extension
                None, // ir.qweb: pure extension
            ]
        );
        // the pure extensions name what they extend
        let inherit_of = |index: usize| defs[index].meta().inherit.clone();
        assert_eq!(inherit_of(2), vec!["ir.actions.act_window.view".to_string()]);
        assert_eq!(inherit_of(4), vec!["ir.attachment".to_string()]);
        assert_eq!(inherit_of(10), vec!["ir.model".to_string()]);
    }

    #[test]
    fn test_tracked_redeclaration_keeps_no_type_slot() {
        // `fields.Many2one(tracking=True)`: the port resets the type-specific
        // slots so the composed field keeps the inherited ones
        let field = tracked(odoo_orm::fields::FieldDef::many2one("user_id", "res.users"));
        assert_eq!(field.tracking, Some(TrackingSpec::Tracked));
        assert!(matches!(field.args, FieldArgs::None));
        // a boolean has no type-specific slot at all
        let field = tracked(odoo_orm::fields::FieldDef::boolean("active"));
        assert_eq!(field.tracking, Some(TrackingSpec::Tracked));
    }

    #[test]
    fn test_registry_is_descendant_includes_the_model_itself() {
        let registry = Registry::init("test_db", Vec::new());
        // the registry is empty here: the ancestor itself counts, the rest not
        assert!(registry_is_descendant(&registry, "mail.thread", "mail.thread").unwrap());
        assert!(!registry_is_descendant(&registry, "mail.message", "mail.thread").unwrap());
    }
}
