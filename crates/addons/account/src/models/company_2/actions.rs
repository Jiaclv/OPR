//! Port of `odoo/addons/account/models/company.py`: the setting and onboarding
//! actions of `ResCompany` (lines 933-960, 1110-1119 and 1158-1159)
//! (unit account-mdl-company_2).

use odoo::prelude::*;

use odoo_orm::method::{Params, Ret};
use odoo_orm::prelude::*;

use super::util::ret_value;

odoo_orm::method! {
    /// `setting_init_bank_account_action(self)` (company.py:933) — `@api.model`:
    /// called by the 'Bank Accounts' button of the setup bar or from the
    /// Financial configuration menu.
    pub async fn setting_init_bank_account_action(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let view_id = ref_id(recs, "account.setup_bank_account_wizard").await?;
        // `{'dialog_size': 'medium', **self.env.context}`
        let mut context = Object::new();
        context.insert("dialog_size".to_string(), v!("medium"));
        for (key, value) in recs.env().context() {
            context.insert(key.clone(), value.clone());
        }
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_window",
            "name": "Setup Bank Account",
            "res_model": "account.setup.bank.manual.config",
            "target": "new",
            "view_mode": "form",
            "views": v!([v!([view_id, v!("form")])]),
            "context": Value::Object(context),
        })))
    }
}

odoo_orm::method! {
    /// `setting_init_credit_card_account_action(self)` (company.py:948) —
    /// `@api.model`: called by the Financial configuration menu 'Add a credit
    /// card account'.
    pub async fn setting_init_credit_card_account_action(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let view_id = ref_id(recs, "account.setup_credit_card_account_wizard").await?;
        // `{'dialog_size': 'medium', **self.env.context}`
        let mut context = Object::new();
        context.insert("dialog_size".to_string(), v!("medium"));
        for (key, value) in recs.env().context() {
            context.insert(key.clone(), value.clone());
        }
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_window",
            "name": "Setup Credit Card Account",
            "res_model": "account.setup.bank.manual.config",
            "target": "new",
            "view_mode": "form",
            "views": v!([v!([view_id, v!("form")])]),
            "context": Value::Object(context),
        })))
    }
}

/// `.id` of an `env.ref` record (`False` when the xml id is missing).
async fn ref_id(recs: &Records, xml_id: &str) -> OdooResult<Value> {
    match recs.env().ref_(xml_id, true).await? {
        Some(view) if !view.is_empty() => Ok(view.id()?.to_value()),
        _ => Ok(Value::Bool(false)),
    }
}

odoo_orm::method! {
    /// `action_save_onboarding_sale_tax(self)` (company.py:1110): set the
    /// onboarding step as done.
    pub async fn action_save_onboarding_sale_tax(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs
            .model("onboarding.onboarding.step")
            .call("action_validate_step", &[v!("account.onboarding_onboarding_step_sales_tax")], &Object::new())
            .await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `action_save_onboarding_company_data(self)` (company.py:1114).
    pub async fn action_save_onboarding_company_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        if recs.get("street").await?.is_truthy() {
            let ref_ = "account.onboarding_onboarding_step_company_data";
            recs
                .model("onboarding.onboarding.step")
                .with_company(recs)
                .await?
                .call("action_validate_step", &[v!(ref_)], &Object::new())
                .await?;
        }
        Ok(Ret::Value(v!({"type": "ir.actions.client", "tag": "soft_reload"})))
    }
}

odoo_orm::method! {
    /// `_action_check_hash_integrity(self)` (company.py:1158) — `@api.model`.
    pub async fn _action_check_hash_integrity(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.env.ref('account.action_report_account_hash_integrity')
        //         .report_action(self.id)` — the method runs on the report
        // action record itself.
        let action = recs
            .env()
            .ref_("account.action_report_account_hash_integrity", true)
            .await?
            .ok_or_else(|| OdooError::missing("account.action_report_account_hash_integrity not found"))?;
        Ok(Ret::Value(ret_value(
            action.call("report_action", &[recs.id()?.to_value()], &Object::new()).await?,
            "ir.actions.report.report_action",
        )?))
    }
}
