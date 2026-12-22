//! Port of `odoo/addons/account/models/ir_http.py` (unit
//! account-mdl-decimal_precision): the `IrHttp` extension exposing the
//! sale-receipts switch in the lazy session info.

use std::sync::Arc;

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;

/// `class IrHttp(models.AbstractModel)` (ir_http.py:4): `_inherit = 'ir.http'`.
pub struct IrHttp;

impl ModelDef for IrHttp {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        // the Python class extends `models.AbstractModel`
        ModelMeta::extending(&["ir.http"]).abstract_()
    }

    fn fields(&self) -> Vec<FieldDef> {
        // the file declares no field of its own
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("lazy_session_info", lazy_session_info).model(),
        ]
    }
}

/// The `Value` of a call that must carry one (`Ret::None` reads as the falsy
/// `False`).
fn call_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

odoo_orm::method! {
    /// `lazy_session_info(self)` (ir_http.py:8), `@api.model`: the session
    /// info of the lazy loading, with the account switches added.
    pub async fn lazy_session_info(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `res = super().lazy_session_info()`
        let mut res = cx
            .call_super(recs, args, kwargs)
            .await
            .and_then(|ret| ret_value_object(ret, "lazy_session_info"))?;
        // `res['show_sale_receipts'] = self.env['ir.config_parameter'].sudo().get_bool('account.show_sale_receipts')`
        let show_sale_receipts = call_value(
            recs.model("ir.config_parameter")
                .sudo(true)
                .call("get_bool", &[v!("account.show_sale_receipts")], &Object::new())
                .await?,
            "ir.config_parameter.get_bool",
        )?;
        res.insert("show_sale_receipts".to_string(), Value::from(show_sale_receipts.is_truthy()));
        Ok(Ret::Value(Value::Object(res)))
    }
}

/// The dict a dynamic call returned.
fn ret_value_object(ret: Ret, what: &str) -> OdooResult<Object> {
    match ret {
        Ret::Value(value) => value
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal(format!("{what} did not return a dict"))),
        _ => Err(OdooError::internal(format!("{what} did not return a dict"))),
    }
}

/// The classes of this Python file, for the unit's `defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(IrHttp)]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_is_an_abstract_extension_of_ir_http() {
        let def = IrHttp;
        assert_eq!(def.module(), "account");
        let meta = def.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["ir.http".to_string()]);
        // `models.AbstractModel`
        assert!(meta.abstract_);
        assert!(def.fields().is_empty());
        let methods = def.methods();
        assert_eq!(methods.len(), 1);
        assert_eq!(methods[0].name, "lazy_session_info");
        assert!(methods[0].flags.model); // @api.model
    }
}
