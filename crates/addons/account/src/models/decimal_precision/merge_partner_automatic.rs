//! Port of `odoo/addons/account/models/merge_partner_automatic.py` (unit
//! account-mdl-decimal_precision): the `BasePartnerMergeAutomaticWizard`
//! extension bypassing the audit trail while merging partners.

use std::sync::Arc;

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::{Method, Params};
use odoo_orm::model_class::ModelMeta;

// `from .mail_message import bypass_token`
use super::mail_message::bypass_token;

/// `class BasePartnerMergeAutomaticWizard(models.TransientModel)`
/// (merge_partner_automatic.py:5): `_inherit = 'base.partner.merge.automatic.wizard'`.
pub struct BasePartnerMergeAutomaticWizard;

impl ModelDef for BasePartnerMergeAutomaticWizard {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        // the Python class extends `models.TransientModel`
        ModelMeta::extending(&["base.partner.merge.automatic.wizard"]).transient()
    }

    fn fields(&self) -> Vec<FieldDef> {
        // the file declares no field of its own
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_update_reference_fields", update_reference_fields)]
    }
}

odoo_orm::method! {
    /// `_update_reference_fields(self, src_partners, dst_partner)`
    /// (merge_partner_automatic.py:8): the merge rewrites the audit-trail
    /// messages of the merged partners, so the guard runs with the bypass
    /// token in the context.
    pub async fn update_reference_fields(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _src_partners: Value = p.get("src_partners", Value::Null)?;
        let _dst_partner: Value = p.get("dst_partner", Value::Null)?;
        p.done()?;
        // `super(BasePartnerMergeAutomaticWizard,
        //        self.with_context(bypass_audit=bypass_token))._update_reference_fields(...)`
        // — the next implementation of the chain, on the bypassed recordset
        let bypassed = recs.with_context(vals! {"bypass_audit": bypass_token()});
        cx.call_super(&bypassed, args, kwargs).await
    }
}

/// The classes of this Python file, for the unit's `defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(BasePartnerMergeAutomaticWizard)]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_is_a_transient_extension() {
        let def = BasePartnerMergeAutomaticWizard;
        assert_eq!(def.module(), "account");
        let meta = def.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["base.partner.merge.automatic.wizard".to_string()]);
        // `models.TransientModel`
        assert!(meta.transient);
        assert!(def.fields().is_empty());
        let methods = def.methods();
        assert_eq!(methods.len(), 1);
        assert_eq!(methods[0].name, "_update_reference_fields");
    }
}
