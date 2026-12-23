//! Port of `odoo/addons/account/models/res_users.py` (unit
//! account-mdl-res_currency): the `ResGroups` class of that file — an
//! extension of `res.users` (the Python class is named `ResGroups` although
//! it extends `res.users`) that cascades the "secured" accounting group.

use odoo::prelude::*;

use odoo_orm::method;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;

/// `class ResGroups(models.Model)` (res_users.py:6): `_inherit = 'res.users'`.
pub struct ResGroups;

impl ModelDef for ResGroups {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["res.users"]) // _inherit, no _name
    }

    fn fields(&self) -> Vec<FieldDef> {
        // the file declares no field of its own
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("_activate_group_account_secured", _activate_group_account_secured).model(),
        ]
    }
}

method! {
    /// `_activate_group_account_secured(self)` (res_users.py:10), `@api.model`:
    /// when the `account.group_account_secured` group exists, apply it to the
    /// holders of the groups it supersedes.
    pub async fn _activate_group_account_secured(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `self.env.ref('account.group_account_secured', raise_if_not_found=False)`
        let Some(group_account_secured) = recs.env().ref_("account.group_account_secured", false).await? else {
            return Ok(Ret::None);
        };
        let groups_with_access = ["account.group_account_readonly", "account.group_account_invoice"];
        for group_name in groups_with_access {
            if let Some(group) = recs.env().ref_(group_name, false).await? {
                // `group.sudo()._apply_group(group_account_secured)`
                group
                    .sudo(true)
                    .call("_apply_group", &[rec_ids_value_or_false(&group_account_secured)?], &Object::new())
                    .await?;
            }
        }
        Ok(Ret::None)
    }
}

/// The ids of a recordset as a dynamic-call argument; an empty recordset is
/// `False`, like a falsy Python recordset.
fn rec_ids_value_or_false(recs: &Records) -> OdooResult<Value> {
    match recs.ids().first() {
        Some(id) => match id.as_i64() {
            Some(db_id) => Ok(Value::Int(db_id)),
            None => Err(OdooError::internal("cannot pass a not-yet-saved recordset through a dynamic call")),
        },
        None => Ok(Value::Bool(false)),
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_is_a_pure_extension_of_res_users() {
        let meta = ResGroups.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["res.users".to_string()]);
        assert!(ResGroups.fields().is_empty());
        let methods = ResGroups.methods();
        assert_eq!(methods.len(), 1);
        assert_eq!(methods[0].name, "_activate_group_account_secured");
        assert!(methods[0].flags.model); // @api.model
    }
}
