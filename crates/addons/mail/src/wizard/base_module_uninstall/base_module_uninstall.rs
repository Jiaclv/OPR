//! Port of `odoo/addons/mail/wizard/base_module_uninstall.py` (unit
//! mail-wiz-base_module_uninstall): `BaseModuleUninstall`, the extension of
//! `base.module.uninstall` (the base addon's uninstall wizard, unit
//! base-ir-module) that considers the mail-thread models only.

use std::sync::Arc;

use odoo_orm::addon::ModelDef;
use odoo_orm::method;
use odoo_orm::method::{Method, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

/// `class BaseModuleUninstall(models.TransientModel)` (base_module_uninstall.py:7):
/// `_inherit = "base.module.uninstall"` — a pure extension of the base addon's
/// uninstall wizard (the class flags of an extension come from the defining
/// definition, so no `.transient()` here).
pub struct BaseModuleUninstall;

impl ModelDef for BaseModuleUninstall {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["base.module.uninstall"]) // _inherit, no _name
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_get_models", _get_models)]
    }
}

method! {
    /// `_get_models(self)` (base_module_uninstall.py:10): consider mail-thread
    /// models only.
    pub async fn _get_models(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // models = super(BaseModuleUninstall, self)._get_models()
        let ret = cx.call_super(recs, args, kwargs).await?;
        let models = match ret {
            Ret::Records(models) => models,
            Ret::Value(value) => recs.model("ir.model").browse(super::ids_of_value(&value)),
            Ret::None => recs.model("ir.model"),
        };
        // return models.filtered('is_mail_thread')
        Ok(Ret::Records(models.filtered_field("is_mail_thread").await?))
    }
}

/// The classes of this unit file, for `defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(BaseModuleUninstall)]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_is_a_pure_extension() {
        let def = BaseModuleUninstall;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["base.module.uninstall".to_string()]);
        let methods = def.methods();
        assert_eq!(
            methods.iter().map(|m| m.name).collect::<Vec<_>>(),
            vec!["_get_models"]
        );
    }
}
