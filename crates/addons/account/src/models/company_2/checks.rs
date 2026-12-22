//! Port of `odoo/addons/account/models/company.py`: the `@api.constrains`
//! methods of `ResCompany` (lines 411-462) (unit account-mdl-company_2).

use chrono::{Datelike, Local};

use odoo::prelude::*;

use odoo_orm::method::{Params, Ret};

use super::util::month_days;

odoo_orm::method! {
    /// `_check_audit_trail_restriction(self)` (company.py:411).
    pub async fn _check_audit_trail_restriction(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let companies = recs
            .filtered(|company| {
                Box::pin(async move {
                    let restrictive = company.get("restrictive_audit_trail").await?;
                    let forced = company.get("force_restrictive_audit_trail").await?;
                    Ok(!restrictive.is_truthy() && forced.is_truthy())
                })
            })
            .await?;
        if !companies.is_empty() {
            return Err(OdooError::validation("Can't disable restricted audit trail: forced by localization."));
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_check_fiscalyear_last_day(self)` (company.py:417): the fiscal year
    /// last day must be a valid day of `fiscalyear_last_month` — unless the
    /// user explicitly chose the 29th of February (there is no
    /// `fiscalyear_last_year` so we do not know his intentions).
    pub async fn _check_fiscalyear_last_day(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for rec in recs.iter() {
            let last_day = rec.get("fiscalyear_last_day").await?;
            let last_month = rec.get("fiscalyear_last_month").await?;
            if last_day == v!(29) && last_month == v!("2") {
                continue;
            }
            let opening_date = rec.get("account_opening_date").await?;
            // `rec.account_opening_date.year` or `datetime.now().year`
            let year = opening_date
                .as_date()
                .map(|date| date.year())
                .unwrap_or_else(|| Local::now().year());
            let month = last_month
                .to_i64()
                .and_then(|month| u32::try_from(month).ok())
                .ok_or_else(|| OdooError::internal("fiscalyear_last_month is not a month number"))?;
            let max_day = month_days(year, month);
            let day = last_day.to_i64().unwrap_or_default();
            if day <= 0 || day > max_day as i64 {
                return Err(OdooError::validation("Invalid fiscal year last day"));
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_check_default_taxes_type(self)` (company.py:457).
    pub async fn _check_default_taxes_type(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for company in recs.iter() {
            let sale_tax = company.recs("account_sale_tax_id").await?;
            if !sale_tax.is_empty() {
                let type_tax_use = sale_tax.get("type_tax_use").await?;
                if type_tax_use != v!("sale") {
                    return Err(OdooError::validation("Default Sale Tax must be a tax with 'Sales' type."));
                }
            }
            let purchase_tax = company.recs("account_purchase_tax_id").await?;
            if !purchase_tax.is_empty() {
                let type_tax_use = purchase_tax.get("type_tax_use").await?;
                if type_tax_use != v!("purchase") {
                    return Err(OdooError::validation("Default Purchase Tax must be a tax with 'Purchases' type."));
                }
            }
        }
        Ok(Ret::None)
    }
}
