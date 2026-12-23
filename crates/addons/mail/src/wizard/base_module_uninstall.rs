//! Port of the wizard files `odoo/addons/mail/wizard: base_module_uninstall.py
//! (13), base_partner_merge_automatic_wizard.py (32), mail_activity_schedule.py
//! (528), mail_activity_schedule_summary.py (17), mail_blacklist_remove.py (22)`
//! (unit mail-wiz-base_module_uninstall), one Rust module per Python file:
//!
//! - [`base_module_uninstall`]: `base_module_uninstall.py` —
//!   `BaseModuleUninstall` (an extension of `base.module.uninstall`), the
//!   uninstall wizard restricted to the mail-thread models;
//! - [`base_partner_merge_automatic_wizard`]: `base_partner_merge_automatic_wizard.py`
//!   — `BasePartnerMergeAutomaticWizard` (an extension of
//!   `base.partner.merge.automatic.wizard`), the merge wizard posting the
//!   merged-partners message on the destination thread;
//! - [`mail_activity_schedule`]: `mail_activity_schedule.py` —
//!   `MailActivitySchedule` (`mail.activity.schedule`), the activity /
//!   activity-plan scheduling wizard, and its line model in
//!   [`mail_activity_schedule_summary`] (`mail.activity.schedule.line`);
//! - [`mail_blacklist_remove`]: `mail_blacklist_remove.py` —
//!   `MailBlacklistRemove` (`mail.blacklist.remove`), the unblacklist wizard.
//!
//! The methods of one model are registered on the model class (other addons
//! override them), so the wizard's own methods call each other through
//! `recs.call(...)`, like Python's `self.method(...)` walks the MRO. The
//! values travelling through those calls follow the port's serialization
//! contract (a `Records` cannot travel inside a `Value`): recordset arguments
//! and results travel as ids (an empty recordset gives `False`), which the
//! [`rec_ids_value`] / [`ids_of_value`] helpers convert.

#[path = "base_module_uninstall/base_module_uninstall.rs"]
mod base_module_uninstall;
#[path = "base_module_uninstall/base_partner_merge_automatic_wizard.rs"]
mod base_partner_merge_automatic_wizard;
#[path = "base_module_uninstall/mail_activity_schedule.rs"]
mod mail_activity_schedule;
#[path = "base_module_uninstall/mail_activity_schedule_computes.rs"]
mod mail_activity_schedule_computes;
#[path = "base_module_uninstall/mail_activity_schedule_summary.rs"]
mod mail_activity_schedule_summary;
#[path = "base_module_uninstall/mail_blacklist_remove.rs"]
mod mail_blacklist_remove;

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;

// ---------------------------------------------------------------------------
// Shared helpers of the submodules.
// ---------------------------------------------------------------------------

/// The value of a `Ret`, for the dispatched calls that return one (`Ret::None`
/// reads as the falsy `False`).
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The `Records` a dynamic call returned (a falsy result travels as an empty
/// recordset browsed on `model`; a plain value carries the ids).
pub(crate) fn ret_records_of(ret: Ret, model: &Records) -> Records {
    match ret {
        Ret::Records(recs) => recs,
        Ret::None => model.browse(()),
        Ret::Value(value) => model.browse(ids_of_value(&value)),
    }
}

/// The ids a recordset passed to a dynamic call stands for (Python `.ids`).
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

/// The ids of a recordset as the `Value` a dynamic-call argument carries (an
/// empty recordset gives `False`, the RPC convention of the dynamic calls; a
/// not-yet-saved record is an error).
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

/// The id of a many2one as the `Value` a `create`/`write` vals dict or a field
/// assignment carries (Python `.id`: `False` when the recordset is empty).
pub(crate) fn id_or_false(recs: &Records) -> OdooResult<Value> {
    match recs.ids().first() {
        Some(id) => Ok(id.to_value()),
        None => Ok(Value::Bool(false)),
    }
}

// ---------------------------------------------------------------------------
// `defs()`: the classes of the unit files, in the order of the Python files.
// ---------------------------------------------------------------------------

/// The model classes of the unit, for `wizard::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    let mut all = Vec::new();
    all.extend(base_module_uninstall::defs());
    all.extend(base_partner_merge_automatic_wizard::defs());
    all.extend(mail_activity_schedule::defs());
    all.extend(mail_activity_schedule_summary::defs());
    all.extend(mail_blacklist_remove::defs());
    all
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
                // base_module_uninstall.py: BaseModuleUninstall extends `base.module.uninstall`
                None,
                // base_partner_merge_automatic_wizard.py: the wizard extends
                // `base.partner.merge.automatic.wizard`
                None,
                // mail_activity_schedule.py: MailActivitySchedule defines `mail.activity.schedule`
                Some("mail.activity.schedule".to_string()),
                // mail_activity_schedule_summary.py: the summary model defines
                // `mail.activity.schedule.line`
                Some("mail.activity.schedule.line".to_string()),
                // mail_blacklist_remove.py: MailBlacklistRemove defines `mail.blacklist.remove`
                Some("mail.blacklist.remove".to_string()),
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
    fn test_ret_value_shapes() {
        assert_eq!(ret_value(Ret::Value(v!(3)), "x").unwrap(), v!(3));
        assert_eq!(ret_value(Ret::None, "x").unwrap(), Value::Bool(false));
        // a recordset result is not a value
        let mut registry = odoo_orm::registry::Registry::init("test_db", Vec::new());
        let mut class = odoo_orm::model_class::ModelClass::new(
            "res.partner",
            odoo_orm::model_class::ModelMeta::new("res.partner"),
        );
        class.fields.insert("id".to_string(), odoo_orm::fields::FieldDef::id());
        registry.set_model("res.partner", Arc::new(class));
        let env = odoo_orm::environments::Environment::null_cursor(Arc::new(registry));
        let recs = env.model("res.partner");
        assert!(ret_value(Ret::Records(recs), "x").is_err());
    }

    #[test]
    fn test_ret_records_of_shapes() {
        let mut registry = odoo_orm::registry::Registry::init("test_db", Vec::new());
        let mut class = odoo_orm::model_class::ModelClass::new(
            "res.partner",
            odoo_orm::model_class::ModelMeta::new("res.partner"),
        );
        class.fields.insert("id".to_string(), odoo_orm::fields::FieldDef::id());
        registry.set_model("res.partner", Arc::new(class));
        let env = odoo_orm::environments::Environment::null_cursor(Arc::new(registry));
        let recs = env.model("res.partner");

        // a Records result comes back as is
        let browsed = recs.browse(vec![Id::Db(1)]);
        assert_eq!(ret_records_of(Ret::Records(browsed.clone()), &recs).ids(), browsed.ids());
        // None and a falsy value read as the empty recordset
        assert!(ret_records_of(Ret::None, &recs).is_empty());
        assert!(ret_records_of(Ret::Value(Value::Bool(false)), &recs).is_empty());
        // an ids value is browsed on the given model
        assert_eq!(
            ret_records_of(Ret::Value(v!([1, 2])), &recs).ids(),
            vec![Id::Db(1), Id::Db(2)]
        );
    }
}
