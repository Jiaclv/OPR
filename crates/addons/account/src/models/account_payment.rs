//! Port of `odoo/addons/account/models/account_payment.py` (1330 lines) and
//! `odoo/addons/account/models/account_payment_method.py` (166 lines)
//! (unit account-mdl-account_payment): `AccountPayment` (`account.payment`,
//! the incoming/outgoing payments), the `AccountMove` extension adding the
//! reverse one2many relation `payment_ids`, `AccountPaymentMethod`
//! (`account.payment.method`) and `AccountPaymentMethodLine`
//! (`account.payment.method.line`).
//!
//! The method bodies live in the submodules next to this file: [`model`] (the
//! `AccountPayment` `ModelDef` description), [`helpers`] (the payment helpers
//! and the move-line preparations), [`compute`] (the compute and search
//! methods), [`crud`] (the low-level methods and the synchronization with
//! `account.move`), [`actions`] (the inverse, the constraints and the
//! business/action methods) and [`payment_method`] (the two classes of
//! account_payment_method.py).

#[path = "account_payment/model.rs"]
pub mod model;
#[path = "account_payment/helpers.rs"]
pub mod helpers;
#[path = "account_payment/compute.rs"]
pub mod compute;
#[path = "account_payment/crud.rs"]
pub mod crud;
#[path = "account_payment/actions.rs"]
pub mod actions;
#[path = "account_payment/payment_method.rs"]
pub mod payment_method;

use std::sync::Arc;

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;

// ---------------------------------------------------------------------------
// Shared helpers (the conventions of the dynamic calls between models).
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

/// The ids of a recordset as the `Value` a dynamic call carries (an empty
/// recordset gives `False`, the RPC convention of the dynamic calls).
pub(crate) fn rec_ids_value_of(recs: &Records) -> OdooResult<Value> {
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

/// Python `.ids`: the database ids of a recordset, possibly empty (new ids
/// are skipped; the callers pass saved recordsets, as Python does).
pub(crate) fn ids_list_value_of(recs: &Records) -> Vec<Value> {
    recs.ids().iter().filter_map(|id| id.as_i64().map(Value::Int)).collect()
}

/// The id of a many2one as the `Value` a `create`/`write` vals dict carries
/// (Python `.id`: `False` when the recordset is empty).
pub(crate) fn m2o_id_value(recs: &Records) -> Value {
    match recs.ids().first() {
        Some(id) => id.to_value(),
        None => Value::Bool(false),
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

/// The records of a `Ret`, for the dynamic calls that return a recordset.
pub(crate) fn ret_records(ret: Ret, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(records) => Ok(records),
        _ => Err(OdooError::internal(format!("{what} did not return a recordset"))),
    }
}

/// The value of a `Ret`, for the dynamic calls that return one.
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        _ => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The value of a `Ret` known to carry one (`Ret::None` reads as the falsy
/// `False`; a recordset result reads as its ids — a `Records` cannot be
/// stored in a `Value`, contract §14).
pub(crate) fn into_value(ret: Ret) -> Value {
    match ret {
        Ret::Value(value) => value,
        Ret::None => Value::Bool(false),
        Ret::Records(recs) => rec_ids_value_of(&recs).unwrap_or(Value::Bool(false)),
    }
}

/// The recordset of a dynamic-call result that carries one. A value result is
/// read back as ids on ``model`` (the RPC shape of a recordset).
pub(crate) fn into_recs(ret: Ret, model: &Records) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        Ret::None => Ok(model.browse(())),
        Ret::Value(value) => Ok(model.browse(ids_of_value(&value))),
    }
}

/// `[(value, label), ...]` as the static selection of a field.
pub(crate) fn selection(pairs: &[(&str, &str)]) -> odoo_orm::fields::SelectionSpec {
    odoo_orm::fields::SelectionSpec::Static(
        pairs.iter().map(|(value, label)| (value.to_string(), label.to_string())).collect(),
    )
}

// ---------------------------------------------------------------------------
// `AccountMove` (account_payment.py:1327).
// ---------------------------------------------------------------------------

/// `class AccountMove(models.Model)` (account_payment.py:1327):
/// `_inherit = 'account.move'`. For optimization purpose, creating the
/// reverse relation of m2o in `_inherits` saves a lot of SQL queries.
pub struct AccountMove;

impl ModelDef for AccountMove {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["account.move"]) // _inherit, no _name
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![FieldDef::one2many("payment_ids", "account.payment", "move_id").string("Payments")]
    }
}

/// The classes of this unit file, in the order of the Python files, for
/// `models::all()`: the two classes of account_payment.py (the `AccountMove`
/// extension included) then the two classes of account_payment_method.py.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(model::AccountPayment),
        Arc::new(AccountMove),
        Arc::new(payment_method::AccountPaymentMethod),
        Arc::new(payment_method::AccountPaymentMethodLine),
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
                Some("account.payment".to_string()),
                None, // the AccountMove extension (_inherit without _name)
                Some("account.payment.method".to_string()),
                Some("account.payment.method.line".to_string()),
            ]
        );
        // the extension only adds the reverse one2many relation
        assert_eq!(defs[1].meta().inherit.as_slice(), &["account.move".to_string()]);
        let move_fields = defs[1].fields();
        assert_eq!(
            move_fields.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(),
            vec!["payment_ids"],
        );
        let o2m = move_fields[0].comodel().unwrap_or_default();
        assert_eq!(o2m, "account.payment");
    }

    #[test]
    fn test_account_payment_meta_describes_the_python_class() {
        let def = model::AccountPayment;
        assert_eq!(def.module(), "account");
        let meta = def.meta();
        // `_name = 'account.payment'`, `_description = "Payment"`,
        // `_order = "date desc, name desc"`, `_check_company_auto = True`
        assert_eq!(meta.name.as_deref(), Some("account.payment"));
        assert_eq!(meta.description.as_deref(), Some("Payment"));
        assert_eq!(meta.order.as_deref(), Some("date desc, name desc"));
        assert!(meta.check_company_auto.unwrap_or(false));
        // `_inherit = ['mail.thread.main.attachment', 'mail.activity.mixin']`
        assert_eq!(
            meta.inherit.as_slice(),
            &["mail.thread.main.attachment".to_string(), "mail.activity.mixin".to_string()]
        );
        // `_check_amount_not_negative = models.Constraint(...)`
        assert_eq!(meta.sql_constraints.len(), 1);
        assert_eq!(meta.sql_constraints[0].name, "_check_amount_not_negative");
        assert_eq!(meta.sql_constraints[0].definition, "CHECK(amount >= 0.0)");
        assert_eq!(meta.sql_constraints[0].message, "The payment amount cannot be negative.");
    }

    #[test]
    fn test_ids_of_value_shapes() {
        assert_eq!(ids_of_value(&v!(42)), vec![Id::Db(42)]);
        assert_eq!(ids_of_value(&v!([1, 2])), vec![Id::Db(1), Id::Db(2)]);
        assert!(ids_of_value(&Value::Bool(false)).is_empty());
        assert!(ids_of_value(&Value::Null).is_empty());
    }

}
