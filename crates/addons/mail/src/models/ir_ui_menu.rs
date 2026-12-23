//! Port of `odoo/addons/mail/models: ir_ui_menu.py (63), ir_ui_view.py (15),
//! ir_websocket.py (100), kpi_provider.py (43), mail_activity.py (1089)` (unit
//! mail-mdl-ir_ui_menu): `IrUiMenu` (`ir.ui.menu` extension), `IrUiView`
//! (`ir.ui.view` extension), `IrWebsocket` (`ir.websocket` extension),
//! `KpiProvider` (`kpi.provider` extension) and `MailActivity`
//! (`mail.activity`).
//!
//! The method bodies live in the submodules next to this file: one module per
//! Python file, and the `mail.activity` model split along its sections
//! (`mail_activity` the model description and the small helpers,
//! `mail_activity_computes` the compute methods, `mail_activity_access` the
//! `_search` / `res_access_*` machinery, `mail_activity_crud` the
//! create/write/unlink overrides and `mail_activity_actions` the business
//! methods).

#[path = "ir_ui_menu/ir_ui_menu.rs"]
pub mod ir_ui_menu;
#[path = "ir_ui_menu/ir_ui_view.rs"]
pub mod ir_ui_view;
#[path = "ir_ui_menu/ir_websocket.rs"]
pub mod ir_websocket;
#[path = "ir_ui_menu/kpi_provider.rs"]
pub mod kpi_provider;
#[path = "ir_ui_menu/mail_activity.rs"]
pub mod mail_activity;
#[path = "ir_ui_menu/mail_activity_access.rs"]
pub mod mail_activity_access;
#[path = "ir_ui_menu/mail_activity_actions.rs"]
pub mod mail_activity_actions;
#[path = "ir_ui_menu/mail_activity_computes.rs"]
pub mod mail_activity_computes;
#[path = "ir_ui_menu/mail_activity_crud.rs"]
pub mod mail_activity_crud;

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::environments::Environment;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;

// ---------------------------------------------------------------------------
// Shared helpers: the dynamic-call plumbing (a recordset travels through a
// dynamic call as its ids, contract §13; the receiver browses them on the
// model it knows).
// ---------------------------------------------------------------------------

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

/// The `Value` a dynamic call returned, when it must carry one (`Ret::None`
/// reads as the falsy `False`).
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The `Records` a dynamic call returned (a falsy recordset travels as an
/// empty one; `Ret::None` or a plain value is an internal error).
pub(crate) fn ret_records(ret: Ret, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        _ => Err(OdooError::internal(format!("{what} did not return a recordset"))),
    }
}

/// A recordset encoded to travel through a dynamic call: `[model, [ids]]`
/// (a `Value` cannot hold a recordset, contract §14; the receiver decodes it
/// with [`records_of_value`] on the model it knows).
pub(crate) fn value_of_records(recs: &Records) -> Value {
    v!([
        recs.model_name(),
        Value::from_vec(recs.ids().iter().map(Id::to_value).collect::<Vec<_>>()),
    ])
}

/// A recordset that travelled through a dynamic call as `[model, [ids]]`
/// (see [`value_of_records`]); a falsy value reads as no record.
pub(crate) fn records_of_value(env: &Environment, value: &Value) -> OdooResult<Option<Records>> {
    let Some(parts) = value.as_slice().filter(|parts| parts.len() == 2) else {
        if value.is_truthy() {
            return Err(OdooError::internal(format!(
                "expected a recordset as [model, ids], got {}",
                value.py_repr()
            )));
        }
        return Ok(None);
    };
    let Some(model_name) = parts[0].as_str() else {
        return Err(OdooError::internal(format!(
            "expected a model name in {}, got {}",
            value.py_repr(),
            parts[0].py_repr()
        )));
    };
    if !env.contains_model(model_name) {
        return Err(OdooError::internal(format!("KeyError: {model_name}")));
    }
    Ok(Some(env.model(model_name).browse(ids_of_value(&parts[1]))))
}

/// The classes of this unit, in the order of the Python files, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(ir_ui_menu::IrUiMenu),
        Arc::new(ir_ui_view::IrUiView),
        Arc::new(ir_websocket::IrWebsocket),
        Arc::new(kpi_provider::KpiProvider),
        Arc::new(mail_activity::MailActivity),
    ]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_defs_lists_the_five_models_in_python_order() {
        let defs = defs();
        let names: Vec<Option<String>> = defs.iter().map(|def| def.meta().name.clone()).collect();
        assert_eq!(
            names,
            vec![
                // ir_ui_menu.py: IrUiMenu extends `ir.ui.menu` (no `_name`)
                None,
                // ir_ui_view.py: IrUiView extends `ir.ui.view` (no `_name`)
                None,
                // ir_websocket.py: IrWebsocket extends `ir.websocket` (no `_name`)
                None,
                // kpi_provider.py: KpiProvider extends `kpi.provider` (no `_name`)
                None,
                // mail_activity.py: MailActivity defines `mail.activity`
                Some("mail.activity".to_string()),
            ]
        );
        let inherits: Vec<Vec<String>> = defs.iter().map(|def| def.meta().inherit.clone()).collect();
        assert_eq!(
            inherits,
            vec![
                vec!["ir.ui.menu".to_string()],
                vec!["ir.ui.view".to_string()],
                vec!["ir.websocket".to_string()],
                vec!["kpi.provider".to_string()],
                vec![],
            ]
        );
    }

    #[test]
    fn test_ids_of_value_shapes() {
        assert_eq!(ids_of_value(&v!(42)), vec![Id::Db(42)]);
        assert_eq!(ids_of_value(&v!([1, 2, 3])), vec![Id::Db(1), Id::Db(2), Id::Db(3)]);
        assert!(ids_of_value(&Value::Bool(false)).is_empty());
        assert!(ids_of_value(&Value::Null).is_empty());
    }

    #[test]
    fn test_recordset_roundtrip_through_a_value() {
        let mut registry = odoo_orm::registry::Registry::init("test_db", Vec::new());
        let mut class = odoo_orm::model_class::ModelClass::new(
            "res.partner",
            odoo_orm::model_class::ModelMeta::new("res.partner"),
        );
        class.fields.insert("id".to_string(), odoo_orm::fields::FieldDef::id());
        registry.set_model("res.partner", Arc::new(class));
        let env = Environment::null_cursor(Arc::new(registry));

        let recs = env.model("res.partner").browse(vec![Id::Db(1), Id::Db(2)]);
        let value = value_of_records(&recs);
        let decoded = records_of_value(&env, &value).unwrap().unwrap();
        assert_eq!(decoded.model_name(), "res.partner");
        assert_eq!(decoded.ids(), recs.ids());

        // a falsy value decodes to no record
        assert!(records_of_value(&env, &Value::Bool(false)).unwrap().is_none());
        // a truthy non-recordset value is an error
        assert!(records_of_value(&env, &v!(42)).is_err());
    }
}
