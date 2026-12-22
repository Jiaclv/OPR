//! Port of `odoo/addons/account/models/onboarding_onboarding.py` (unit
//! account-mdl-decimal_precision): the `OnboardingOnboarding` extension with
//! the invoice and dashboard onboarding panels of accounting.

use std::sync::Arc;

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;

/// `class OnboardingOnboarding(models.Model)` (onboarding_onboarding.py:6):
/// `_inherit = 'onboarding.onboarding'`.
pub struct OnboardingOnboarding;

impl ModelDef for OnboardingOnboarding {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["onboarding.onboarding"]) // _inherit, no _name
    }

    fn fields(&self) -> Vec<FieldDef> {
        // the file declares no field of its own
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("action_close_panel_account_invoice", action_close_panel_account_invoice).model(),
            Method::new("_prepare_rendering_values", prepare_rendering_values),
            // @api.model
            Method::new("action_close_panel_account_dashboard", action_close_panel_account_dashboard).model(),
        ]
    }
}

/// The database id of a single-record recordset.
fn int_id_of(recs: &Records, what: &str) -> OdooResult<i64> {
    recs.ids()
        .first()
        .and_then(|id| id.as_i64())
        .ok_or_else(|| OdooError::internal(format!("{what} has no database id")))
}

odoo_orm::method! {
    /// `action_close_panel_account_invoice(self)` (onboarding_onboarding.py:11),
    /// `@api.model` — Invoice Onboarding.
    pub async fn action_close_panel_account_invoice(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `self.action_close_panel('account.onboarding_onboarding_account_invoice')`
        recs.call("action_close_panel", &[v!("account.onboarding_onboarding_account_invoice")], &Object::new()).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_prepare_rendering_values(self)` (onboarding_onboarding.py:14):
    /// compute existence of invoices for company.
    pub async fn prepare_rendering_values(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // `if self == self.env.ref('account.onboarding_onboarding_account_invoice',
        //                         raise_if_not_found=False):`
        let invoice_onboarding = recs.env().ref_("account.onboarding_onboarding_account_invoice", false).await?;
        if invoice_onboarding.as_ref() == Some(recs) {
            // `step = self.env.ref('account.onboarding_onboarding_step_create_invoice',
            //                      raise_if_not_found=False)`
            if let Some(step) = recs.env().ref_("account.onboarding_onboarding_step_create_invoice", false).await? {
                // `if step and step.current_step_state == 'not_done':`
                if step.get("current_step_state").await?.to_string() == "not_done" {
                    // `if self.env['account.move'].search_count(
                    //     [('company_id', '=', self.env.company.id), ('move_type', '=', 'out_invoice')],
                    //     limit=1):`
                    let company_id = int_id_of(&recs.env().company().await?, "the env company")?;
                    let has_invoices = recs
                        .model("account.move")
                        .search_count(&v!([v!(["company_id", "=", company_id]), v!(["move_type", "=", "out_invoice"])]), Some(1))
                        .await?;
                    if has_invoices > 0 {
                        // `step.action_set_just_done()`
                        step.call("action_set_just_done", &[], &Object::new()).await?;
                    }
                }
            }
        }
        // `return super()._prepare_rendering_values()`
        cx.call_super(recs, args, kwargs).await
    }
}

odoo_orm::method! {
    /// `action_close_panel_account_dashboard(self)` (onboarding_onboarding.py:28),
    /// `@api.model` — Dashboard Onboarding.
    pub async fn action_close_panel_account_dashboard(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `self.action_close_panel('account.onboarding_onboarding_account_dashboard')`
        recs.call("action_close_panel", &[v!("account.onboarding_onboarding_account_dashboard")], &Object::new()).await?;
        Ok(Ret::None)
    }
}

/// The classes of this Python file, for the unit's `defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(OnboardingOnboarding)]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_methods_match_the_python_extension() {
        let def = OnboardingOnboarding;
        assert_eq!(def.module(), "account");
        let meta = def.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["onboarding.onboarding".to_string()]);
        assert!(def.fields().is_empty());
        let methods = def.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec!["action_close_panel_account_invoice", "_prepare_rendering_values", "action_close_panel_account_dashboard"]
        );
        // @api.model on the two panel actions
        assert!(methods[0].flags.model);
        assert!(methods[2].flags.model);
        assert!(!methods[1].flags.model);
    }
}
