//! Port of `odoo/addons/portal/models/res_users_apikeys_description.py` (unit
//! portal-mdl-ir_http): the `res.users.apikeys.description` extension letting
//! portal users create API keys when `portal.allow_api_keys` is set.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

/// The `Value` a dynamic call returned, when it must carry one (`Ret::None`
/// reads as the falsy `False`).
fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// `class ResUsersApikeysDescription(models.TransientModel)`,
/// `_inherit = 'res.users.apikeys.description'`
/// (res_users_apikeys_description.py:8).
pub struct ResUsersApikeysDescription;

impl ModelDef for ResUsersApikeysDescription {
    fn module(&self) -> &'static str {
        "portal"
    }

    fn meta(&self) -> ModelMeta {
        // models.TransientModel
        ModelMeta::extending(&["res.users.apikeys.description"]).transient()
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("check_access_make_key", check_access_make_key)]
    }
}

odoo_orm::method! {
    /// `check_access_make_key(self)` (res_users_apikeys_description.py:11):
    /// the base access check, relaxed for portal users when the
    /// `portal.allow_api_keys` parameter is set.
    async fn check_access_make_key(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // try:
        //     return super().check_access_make_key()
        // except AccessError:
        match cx.call_super(recs, args, kwargs).await {
            Ok(ret) => return Ok(ret),
            Err(exc @ OdooError::AccessError(_)) => {
                // if self.env['ir.config_parameter'].sudo().get_bool(
                //     'portal.allow_api_keys'):
                let allowed = ret_value(
                    recs.model("ir.config_parameter")
                        .sudo(true)
                        .call("get_bool", &[v!("portal.allow_api_keys")], &Object::new())
                        .await?,
                    "ir.config_parameter.get_bool",
                )?;
                if allowed.is_truthy() {
                    // if self.env.user._is_portal():
                    //     return
                    // else:
                    //     raise AccessError(
                    //         _("Only internal and portal users can create API keys"))
                    let is_portal = ret_value(
                        recs.env().user().call("_is_portal", &[], &Object::new()).await?,
                        "res.users._is_portal",
                    )?;
                    if is_portal.is_truthy() {
                        return Ok(Ret::None);
                    }
                    return Err(OdooError::access(
                        "Only internal and portal users can create API keys",
                    ));
                }
                // raise
                return Err(exc);
            }
            // the other exceptions propagate, like the Python `except
            // AccessError` scoping
            Err(exc) => return Err(exc),
        }
    }
}

/// The classes of this file, for the unit's `defs()`.
pub fn defs() -> Vec<std::sync::Arc<dyn ModelDef>> {
    vec![std::sync::Arc::new(ResUsersApikeysDescription)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The extension shape: one transient extension, one method.
    #[test]
    fn extension_shape() {
        assert_eq!(ResUsersApikeysDescription.meta().name, None);
        assert_eq!(ResUsersApikeysDescription.meta().inherit, vec!["res.users.apikeys.description".to_string()]);
        assert!(ResUsersApikeysDescription.meta().transient);
        assert!(ResUsersApikeysDescription.fields().is_empty());
        assert_eq!(
            ResUsersApikeysDescription.methods().iter().map(|method| method.name).collect::<Vec<_>>(),
            ["check_access_make_key"],
        );
    }

    /// `ret_value` reads `Ret::None` as the falsy `False`.
    #[test]
    fn ret_value_none_is_falsy() {
        assert_eq!(ret_value(Ret::None, "x").unwrap(), v!(false));
    }
}
