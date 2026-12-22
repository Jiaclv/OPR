//! Port of `odoo/addons/account/models/company.py`: `create` (lines 642-654)
//! and `write` (lines 896-930) of `ResCompany`
//! (unit account-mdl-company_2).

use odoo::prelude::*;

use odoo_orm::method::{Params, Ret};

use super::util::{id_or_false, rec_ids_value, ret_value};
use super::SOFT_LOCK_DATE_FIELDS;

odoo_orm::method! {
    /// `create(self, vals_list)` (company.py:642) — `@api.model_create_multi`:
    /// create the companies, load the chart template of the parent in the
    /// precommit and create the batch-payment sequence.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let companies = match cx.call_super(recs, args, kwargs).await? {
            Ret::Records(companies) => companies,
            _ => return Err(OdooError::internal("res.company.create: super() did not return a recordset")),
        };
        for company in companies.iter() {
            // `if root_template := company.parent_ids[0].chart_template:` — an
            // empty parent list is an IndexError in Python (a created company
            // always has a partner-linked root; `at` reports it the same way)
            let first_parent = company.recs("parent_ids").await?.at(0)?;
            let root_template = first_parent.get("chart_template").await?;
            if root_template.is_truthy() {
                let chart_template = recs.model("account.chart.template");
                let company_for_callback = company.clone();
                let root_template_for_callback = root_template.clone();
                recs.env().cr().precommit.add(move || {
                    let chart_template = chart_template.clone();
                    let company = company_for_callback.clone();
                    let root_template = root_template_for_callback.clone();
                    Box::pin(async move {
                        // `account.chart.template._load(root_template, company, install_demo=False)`
                        // — the company travels as ids through the dynamic call.
                        chart_template
                            .call(
                                "_load",
                                &[root_template, rec_ids_value(&company)?],
                                &vals! {"install_demo": false},
                            )
                            .await?;
                        Ok(())
                    })
                });
            }
            company.call("_create_batch_payment_sequence", &[], &Object::new()).await?;
        }
        Ok(Ret::Records(companies))
    }
}

odoo_orm::method! {
    /// `write(self, vals)` (company.py:896).
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Value = p.get("vals", Value::Bool(false))?;
        p.done()?;

        ret_value(recs.call("_validate_locks", &[vals.clone()], &Object::new()).await?, "_validate_locks")?;

        // Python: self.env['res.company'].invalidate_model(fnames=[...]) — the
        // user lock date fields whose source is in the vals
        let user_fields: Vec<String> = super::LOCK_DATE_FIELDS
            .iter()
            .filter(|field| vals.contains_key(field))
            .map(|field| format!("user_{field}"))
            .collect();
        let user_field_names: Vec<&str> = user_fields.iter().map(String::as_str).collect();
        recs.model("res.company").invalidate_model(Some(&user_field_names), true).await?;

        if vals.get("fiscalyear_last_day").map(Value::is_truthy).unwrap_or(false)
            || vals.get("fiscalyear_last_month").map(Value::is_truthy).unwrap_or(false)
        {
            // Python: `self.env.cr.cache.pop(key, None)`
            let cache = &recs.env().cr().cache;
            let mut cache = cache.lock().unwrap_or_else(|e| e.into_inner());
            cache.remove("cached_fiscalyears_by_company");
            cache.remove("res_currency_to_company_rates");
        }

        // Reflect the change on accounts
        for company in recs.iter() {
            if vals.get("bank_account_code_prefix").map(Value::is_truthy).unwrap_or(false) {
                let new_bank_code = if vals.get("bank_account_code_prefix").map(Value::is_truthy).unwrap_or(false) {
                    vals.get("bank_account_code_prefix").cloned().unwrap_or(Value::Bool(false))
                } else {
                    company.get("bank_account_code_prefix").await?
                };
                let old_code = company.get("bank_account_code_prefix").await?;
                company.call("reflect_code_prefix_change", &[old_code, new_bank_code], &Object::new()).await?;
            }

            if vals.get("cash_account_code_prefix").map(Value::is_truthy).unwrap_or(false) {
                let new_cash_code = if vals.get("cash_account_code_prefix").map(Value::is_truthy).unwrap_or(false) {
                    vals.get("cash_account_code_prefix").cloned().unwrap_or(Value::Bool(false))
                } else {
                    company.get("cash_account_code_prefix").await?
                };
                let old_code = company.get("cash_account_code_prefix").await?;
                company.call("reflect_code_prefix_change", &[old_code, new_cash_code], &Object::new()).await?;
            }

            // forbid the change of currency_id if there are already some accounting entries existing
            if let Some(new_currency) = vals.get("currency_id") {
                let current_currency = company.recs("currency_id").await?;
                if !new_currency.py_eq(&id_or_false(&current_currency)?) {
                    let root = company.recs("root_id").await?;
                    let existing = ret_value(root.call("_existing_accounting", &[], &Object::new()).await?, "_existing_accounting")?;
                    if existing.is_truthy() {
                        return Err(OdooError::user(
                            "You cannot change the currency of the company since some journal items already exist",
                        ));
                    }
                }
            }
        }

        cx.call_super(recs, args, kwargs).await?;

        // We revoke all active exceptions affecting the changed lock dates and
        // recreate them (with the updated lock dates)
        let changed_soft_lock_fields: Vec<Value> = SOFT_LOCK_DATE_FIELDS
            .iter()
            .filter(|field| vals.contains_key(field))
            .map(|field| Value::from(*field))
            .collect();
        for company in recs.iter() {
            let lock_exception = recs.model("account.lock_exception");
            let domain = ret_value(
                lock_exception
                    .call(
                        "_get_active_exceptions_domain",
                        &[rec_ids_value(&company.clone())?, Value::from_vec(changed_soft_lock_fields.clone())],
                        &Object::new(),
                    )
                    .await?,
                "_get_active_exceptions_domain",
            )?;
            let active_exceptions = lock_exception.search(&domain, 0, None, None).await?;
            active_exceptions.call("_recreate", &[], &Object::new()).await?;
        }

        // Python returns the result of `super().write(vals)` (None).
        Ok(Ret::None)
    }
}
