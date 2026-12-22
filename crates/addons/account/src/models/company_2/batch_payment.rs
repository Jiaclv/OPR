//! Port of `odoo/addons/account/models/company.py`: the delegated field names
//! and the batch-payment sequence / onboarding helpers of `ResCompany`
//! (lines 394-408 and 613-639) (unit account-mdl-company_2).

use odoo::prelude::*;

use odoo_orm::method::{Params, Ret};

use super::util::{id_or_false, ret_value};

odoo_orm::method! {
    /// `get_next_batch_payment_communication(self)` (company.py:394): when in
    /// need of a batch payment communication reference (several invoices paid
    /// at the same time) use `batch_payment_sequence_id` to get it (eventually
    /// create it first): e.g `BATCH/2024/00001`.
    pub async fn get_next_batch_payment_communication(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let sequence = recs.sudo(true).recs("batch_payment_sequence_id").await?;
        Ok(Ret::Value(ret_value(
            sequence.call("next_by_id", &[], &Object::new()).await?,
            "ir.sequence.next_by_id",
        )?))
    }
}

odoo_orm::method! {
    /// `_get_company_root_delegated_field_names(self)` (company.py:402): the
    /// fields the branches delegate to the company root.
    pub async fn _get_company_root_delegated_field_names(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let base = ret_value(cx.call_super(recs, args, kwargs).await?, "_get_company_root_delegated_field_names")?;
        let mut names = base.as_slice().unwrap_or(&[]).to_vec();
        names.extend([
            v!("fiscalyear_last_day"),
            v!("fiscalyear_last_month"),
            v!("account_storno"),
            v!("tax_exigibility"),
        ]);
        Ok(Ret::Value(Value::from_vec(names)))
    }
}

odoo_orm::method! {
    /// `_initiate_account_onboardings(self)` (company.py:613).
    pub async fn _initiate_account_onboardings(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let account_onboarding_routes = v!(["account_dashboard", "account_return_dashboard"]);
        let onboardings = recs
            .model("onboarding.onboarding")
            .sudo(true)
            .search(&v!([v!(["route_name", "in", account_onboarding_routes])]), 0, None, None)
            .await?;
        for company in recs.iter() {
            let _ = onboardings.with_company(&company).await?.call("_search_or_create_progress", &[], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_get_batch_payment_sequence_values(self)` (company.py:622).
    pub async fn _get_batch_payment_sequence_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        Ok(Ret::Value(v!({
            "name": "Group Payments Number Sequence",
            "implementation": "no_gap",
            "padding": 5,
            "use_date_range": true,
            "company_id": recs.id()?.to_value(),
            "prefix": "GROUP/%(range_year)s/",
        })))
    }
}

odoo_orm::method! {
    /// `_create_batch_payment_sequence(self)` (company.py:633).
    pub async fn _create_batch_payment_sequence(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for company in recs.iter() {
            let existing = company.recs("batch_payment_sequence_id").await?;
            if existing.is_empty() {
                let values = ret_value(
                    company.call("_get_batch_payment_sequence_values", &[], &Object::new()).await?,
                    "_get_batch_payment_sequence_values",
                )?;
                let values = values
                    .as_object()
                    .cloned()
                    .ok_or_else(|| OdooError::internal("_get_batch_payment_sequence_values did not return a dict"))?;
                let sequence = recs.model("ir.sequence").sudo(true).create(vec![values]).await?;
                company.set("batch_payment_sequence_id", id_or_false(&sequence)?).await?;
            }
        }
        Ok(Ret::None)
    }
}
