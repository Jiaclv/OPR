//! Port of `odoo/addons/account/wizard/base_partner_merge.py` (unit
//! account-wiz-account_resequence): `BasePartnerMergeAutomaticWizard`, the
//! extension of `base.partner.merge.automatic.wizard` (the base addon's merge
//! wizard, unit base-partner-merge) with the account ranking fields.

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

use super::ret_value;

// ---------------------------------------------------------------------------
// `BasePartnerMergeAutomaticWizard` (base_partner_merge.py:4-11).
// ---------------------------------------------------------------------------

/// `class BasePartnerMergeAutomaticWizard(models.TransientModel)` (base_partner_merge.py:4):
/// `_inherit = 'base.partner.merge.automatic.wizard'` — a pure extension of
/// the base addon's wizard.
pub struct BasePartnerMergeAutomaticWizard;

impl ModelDef for BasePartnerMergeAutomaticWizard {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["base.partner.merge.automatic.wizard"]) // _inherit, no _name
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_get_summable_fields", _get_summable_fields)]
    }
}

method! {
    /// `_get_summable_fields(self)` (base_partner_merge.py:7): add to
    /// summable fields list, fields created in this module.
    /// - customer_rank and supplier_rank will have a better ranking for the merged partner
    pub async fn _get_summable_fields(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let base = ret_value(cx.call_super(recs, args, kwargs).await?, "_get_summable_fields")?;
        let mut fields = base.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
        fields.push(v!("customer_rank"));
        fields.push(v!("supplier_rank"));
        Ok(Ret::Value(Value::from_vec(fields)))
    }
}

/// The classes of this unit file, for `defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(BasePartnerMergeAutomaticWizard)]
}
