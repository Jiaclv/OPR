//! Port of `odoo/addons/mail/models/ir_default.py` (unit mail-mdl-fetchmail):
//! the `ir.default` extension forbidding default values on the mail models.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::{Method, Ret};
use odoo_orm::prelude::*;

/// `class IrDefault(models.Model)` (ir_default.py:7): a pure extension of
/// `ir.default`.
pub struct IrDefault;

impl ModelDef for IrDefault {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.default"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_check_accessible_field_id", _check_accessible_field_id)]
    }
}

odoo_orm::method! {
    /// `_check_accessible_field_id(self)` (ir_default.py:10): refuse default
    /// values on the mail models, then run the base check.
    pub(super) async fn _check_accessible_field_id(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        const FORBIDDEN_MODELS: [&str; 4] = [
            "mail.message",
            "mail.notification",
            "mail.message.schedule",
            "mail.activity",
        ];
        for field in recs.recs("field_id").await?.sudo(true).iter() {
            let model = field.get("model").await?;
            if FORBIDDEN_MODELS.contains(&model.to_string().as_str()) {
                return Err(OdooError::access(
                    "You are not allowed to set default values on this model.",
                ));
            }
        }
        cx.call_super(recs, args, kwargs).await?;
        Ok(Ret::None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_and_registration() {
        let meta = IrDefault.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["ir.default".to_string()]);
        let methods = IrDefault.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(names, vec!["_check_accessible_field_id"]);
    }
}
