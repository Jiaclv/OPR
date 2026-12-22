//! Port of `odoo/addons/account/models/account_payment.py` lines 447-923:
//! the COMPUTE METHODS section of `AccountPayment` — the compute methods, the
//! stat buttons, the duplicate detection and the search helper
//! (unit account-mdl-account_payment).

use std::collections::HashMap;

use odoo::prelude::*;

use odoo_orm::fields::field_key;
use odoo_orm::identifiers::Id;
use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;
use odoo_tools::sql::{SQL, SqlArg};

use super::helpers::{
    currency_convert, currency_is_zero, fetch_duplicate_reference_impl, seek_for_lines_impl, sum_of,
};
use super::{
    into_value, ids_list_value_of, ids_of_value, m2o_id_value, origin_id_of, rec_ids_value_of, ret_records,
    ret_value,
};

// ---------------------------------------------------------------------------
// COMPUTE METHODS (account_payment.py:447-923).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_compute_name(self)` (account_payment.py:452).
    pub async fn _compute_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for payment in recs.iter() {
            let state = payment.get("state").await?;
            let state_in = state == v!("paid") || state == v!("reconciled");
            let name = payment.get("name").await?;
            let move_rec = payment.recs("move_id").await?;
            if payment.id()?.is_truthy()
                && (!name.is_truthy() || (!move_rec.is_empty() && name != move_rec.get("name").await?))
                && state_in
            {
                let new_name = if move_rec.get("name").await?.is_truthy() {
                    move_rec.get("name").await?
                } else {
                    let sequence = recs
                        .model("ir.sequence")
                        .with_company(&payment.recs("company_id").await?)
                        .await?;
                    into_value(
                        sequence
                            .call(
                                "next_by_code",
                                &[v!("account.payment")],
                                &vals! {"sequence_date": payment.get("date").await?},
                            )
                            .await?,
                    )
                };
                payment.set("name", new_name).await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_commercial_partner_id(self)` (account_payment.py:464).
    pub async fn _compute_commercial_partner_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for payment in recs.iter() {
            let commercial_partner = payment.recs("partner_id").await?.recs("commercial_partner_id").await?;
            payment.set("commercial_partner_id", m2o_id_value(&commercial_partner)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_journal_id(self)` (account_payment.py:469).
    pub async fn _compute_journal_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for payment in recs.iter() {
            // default customer payment method logic
            let partner = payment.recs("commercial_partner_id").await?;
            let payment_type_value = payment.get("payment_type").await?;
            let payment_type = if payment_type_value == v!("inbound") || payment_type_value == v!("outbound") {
                payment_type_value.as_str().map(str::to_string)
            } else {
                None
            };
            if payment.origin().is_empty() && (!partner.is_empty() || payment_type.is_some()) {
                let field_name =
                    format!("property_{}_payment_method_line_id", payment_type.as_deref().unwrap_or("None"));
                let default_payment_method_line = partner
                    .with_company(&payment.recs("company_id").await?)
                    .await?
                    .recs(&field_name)
                    .await?;
                let journal = default_payment_method_line.recs("journal_id").await?;
                if !journal.is_empty() {
                    payment.set("journal_id", m2o_id_value(&journal)).await?;
                    continue;
                }
            }

            let company = {
                let company_rec = payment.recs("company_id").await?;
                if company_rec.is_empty() {
                    recs.env().company().await?
                } else {
                    company_rec
                }
            };
            let journal = payment.recs("journal_id").await?;
            if journal.is_empty() || company != journal.recs("company_id").await? {
                let check = ret_value(
                    recs.model("account.journal")
                        .call("_check_company_domain", &[rec_ids_value_of(&company)?], &Object::new())
                        .await?,
                    "account.journal._check_company_domain",
                )?;
                let mut domain: Vec<Value> = check.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
                domain.push(v!(["type", "in", v!(["bank", "cash", "credit"])]));
                let found = recs
                    .model("account.journal")
                    .search(&Value::from_vec(domain), 0, Some(1), None)
                    .await?;
                payment.set("journal_id", m2o_id_value(&found)).await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_company_id(self)` (account_payment.py:490).
    pub async fn _compute_company_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for payment in recs.iter() {
            let journal_company = payment.recs("journal_id").await?.recs("company_id").await?;
            let parent_ids = payment.recs("company_id").await?.recs("parent_ids").await?;
            if !parent_ids.contains(&journal_company)? {
                let accessible_branches = if journal_company.is_empty() {
                    recs.env().company().await?
                } else {
                    journal_company
                }
                .call("_accessible_branches", &[], &Object::new())
                .await?;
                let branches = ret_records(accessible_branches, "_accessible_branches")?;
                payment.set("company_id", m2o_id_value(&branches.slice(0, Some(1)))).await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_state(self)` (account_payment.py:496).
    pub async fn _compute_state(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let mut paid_payments_to_recompute = recs.model("account.payment");
        for payment in recs.iter() {
            if !payment.get("state").await?.is_truthy() {
                payment.set("state", v!("draft")).await?;
            }
            // paid --> reconciled
            let state = payment.get("state").await?;
            let move_rec = payment.recs("move_id").await?;
            if !move_rec.is_empty() && (state == v!("paid") || state == v!("reconciled")) {
                let (liquidity, _counterpart, _writeoff) = seek_for_lines_impl(&payment).await?;
                let residual = sum_of(&liquidity.mapped("amount_residual").await?)?;
                let company_currency = move_rec.recs("company_currency_id").await?;
                let new_state = if currency_is_zero(&company_currency, residual).await? {
                    v!("reconciled")
                } else {
                    v!("paid")
                };
                payment.set("state", new_state).await?;
            }
            let invoices = payment.recs("reconciled_invoice_ids").await?;
            let bills = payment.recs("reconciled_bill_ids").await?;
            let mut all_invoices_paid = false;
            if !invoices.is_empty() {
                all_invoices_paid = true;
                for inv in invoices.iter() {
                    if inv.get("payment_state").await? != v!("paid") {
                        all_invoices_paid = false;
                        break;
                    }
                }
            }
            let mut all_bills_paid = false;
            if !bills.is_empty() {
                all_bills_paid = true;
                for bill in bills.iter() {
                    if bill.get("payment_state").await? != v!("paid") {
                        all_bills_paid = false;
                        break;
                    }
                }
            }
            let outstanding_account_type = payment.get("outstanding_account_type").await?;
            let state = payment.get("state").await?;
            if state == v!("paid")
                && outstanding_account_type != v!("asset_cash")
                && (all_invoices_paid || all_bills_paid)
            {
                payment.set("state", v!("reconciled")).await?;
                paid_payments_to_recompute = paid_payments_to_recompute | payment;
            }
        }
        recs.env()
            .add_to_compute(&field_key("account.payment", "is_matched"), &paid_payments_to_recompute)?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_reconciliation_status(self)` (account_payment.py:521): compute
    /// the field indicating if the payments are already reconciled with
    /// something. This field is used for display purpose (e.g. display the
    /// 'reconcile' button redirecting to the reconciliation widget).
    pub async fn _compute_reconciliation_status(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for pay in recs.iter() {
            let (liquidity_lines, counterpart_lines, writeoff_lines) = seek_for_lines_impl(&pay).await?;

            if pay.recs("outstanding_account_id").await?.is_empty() {
                pay.set("is_reconciled", Value::Bool(false)).await?;
                let is_matched = Value::Bool(pay.get("state").await? == v!("reconciled"));
                pay.set("is_matched", is_matched).await?;
            } else {
                let currency = pay.recs("currency_id").await?;
                let move_rec = pay.recs("move_id").await?;
                if currency.is_empty() || !pay.id()?.is_truthy() || move_rec.is_empty() {
                    pay.set("is_reconciled", Value::Bool(false)).await?;
                    pay.set("is_matched", Value::Bool(false)).await?;
                } else {
                    let amount = pay
                        .get("amount")
                        .await?
                        .to_f64()
                        .ok_or_else(|| OdooError::internal("payment amount is not a float"))?;
                    if currency_is_zero(&currency, amount).await? {
                        pay.set("is_reconciled", Value::Bool(true)).await?;
                        pay.set("is_matched", Value::Bool(true)).await?;
                    } else {
                        let company_currency = pay.recs("company_id").await?.recs("currency_id").await?;
                        let residual_field = if currency == company_currency {
                            "amount_residual"
                        } else {
                            "amount_residual_currency"
                        };
                        let journal_default_account = pay.recs("journal_id").await?.recs("default_account_id").await?;
                        if !journal_default_account.is_empty()
                            && liquidity_lines.mapped_recs("account_id").await?.contains(&journal_default_account)?
                        {
                            // Allow user managing payments without any statement lines by using the bank account directly.
                            // In that case, the user manages transactions only using the register payment wizard.
                            pay.set("is_matched", Value::Bool(true)).await?;
                        } else {
                            let residual = sum_of(&liquidity_lines.mapped(residual_field).await?)?;
                            let is_matched = Value::Bool(currency_is_zero(&currency, residual).await?);
                            pay.set("is_matched", is_matched).await?;
                        }

                        let reconcile_lines = (counterpart_lines + writeoff_lines)
                            .filtered_field("account_id.reconcile")
                            .await?;
                        let residual = sum_of(&reconcile_lines.mapped(residual_field).await?)?;
                        let is_reconciled = Value::Bool(currency_is_zero(&currency, residual).await?);
                        pay.set("is_reconciled", is_reconciled).await?;
                    }
                }
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_transaction_uuid(self)` (account_payment.py:550): TO BE OVERRIDDEN.
    pub async fn _compute_transaction_uuid(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        // Python: `pass`
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_get_method_codes_using_bank_account(self)` (account_payment.py:555)
    /// — `@api.model`.
    pub async fn _get_method_codes_using_bank_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::Value(v!(["manual"])))
    }
}

odoo_orm::method! {
    /// `_get_method_codes_needing_bank_account(self)` (account_payment.py:559)
    /// — `@api.model`.
    pub async fn _get_method_codes_needing_bank_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::Value(v!([])))
    }
}

odoo_orm::method! {
    /// `action_open_business_doc(self)` (account_payment.py:562).
    pub async fn action_open_business_doc(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let id = recs.id()?;
        Ok(Ret::Value(v!({
            "name": "Payment",
            "type": "ir.actions.act_window",
            "views": v!([v!([v!(false), v!("form")])]),
            "res_model": "account.payment",
            "res_id": id.to_value(),
        })))
    }
}

odoo_orm::method! {
    /// `_compute_show_require_partner_bank(self)` (account_payment.py:572):
    /// computes if the destination bank account must be displayed in the
    /// payment form view. By default, it won't be displayed but some modules
    /// might change that, depending on the payment type.
    pub async fn _compute_show_require_partner_bank(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let codes_using_bank_account = ret_value(
            recs.call("_get_method_codes_using_bank_account", &[], &Object::new()).await?,
            "_get_method_codes_using_bank_account",
        )?;
        let codes_needing_bank_account = ret_value(
            recs.call("_get_method_codes_needing_bank_account", &[], &Object::new()).await?,
            "_get_method_codes_needing_bank_account",
        )?;
        for payment in recs.iter() {
            let journal_type = payment.recs("journal_id").await?.get("type").await?;
            if journal_type == v!("cash") {
                payment.set("show_partner_bank_account", Value::Bool(false)).await?;
            } else {
                let code = payment.get("payment_method_code").await?;
                let using = codes_using_bank_account
                    .as_slice()
                    .map(|items| items.iter().any(|item| item.py_eq(&code)))
                    .unwrap_or(false);
                payment.set("show_partner_bank_account", Value::Bool(using)).await?;
            }
            let code = payment.get("payment_method_code").await?;
            let needing = codes_needing_bank_account
                .as_slice()
                .map(|items| items.iter().any(|item| item.py_eq(&code)))
                .unwrap_or(false);
            let is_draft = payment.get("state").await? == v!("draft");
            payment.set("require_partner_bank_account", Value::Bool(is_draft && needing)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_amount_company_currency_signed(self)` (account_payment.py:583).
    pub async fn _compute_amount_company_currency_signed(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for payment in recs.iter() {
            let move_rec = payment.recs("move_id").await?;
            if !move_rec.is_empty() {
                let (liquidity_lines, _counterpart, _writeoff) = seek_for_lines_impl(&payment).await?;
                let total = sum_of(&liquidity_lines.mapped("balance").await?)?;
                payment.set("amount_company_currency_signed", Value::from(total)).await?;
            } else {
                let amount_signed = payment
                    .get("amount_signed")
                    .await?
                    .to_f64()
                    .ok_or_else(|| OdooError::internal("amount_signed is not a float"))?;
                let converted = currency_convert(
                    &payment.recs("currency_id").await?,
                    amount_signed,
                    &payment.recs("company_currency_id").await?,
                    &payment.recs("company_id").await?,
                    &payment.get("date").await?,
                )
                .await?;
                payment.set("amount_company_currency_signed", Value::from(converted)).await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_amount_signed(self)` (account_payment.py:597).
    pub async fn _compute_amount_signed(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for payment in recs.iter() {
            let amount = payment
                .get("amount")
                .await?
                .to_f64()
                .ok_or_else(|| OdooError::internal("payment amount is not a float"))?;
            if payment.get("payment_type").await? == v!("outbound") {
                payment.set("amount_signed", Value::from(-amount)).await?;
            } else {
                payment.set("amount_signed", Value::from(amount)).await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_available_partner_bank_ids(self)` (account_payment.py:605).
    pub async fn _compute_available_partner_bank_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for pay in recs.iter() {
            let company_banks = pay.recs("journal_id").await?.recs("bank_account_id").await?;
            let pay_company_id = m2o_id_value(&pay.recs("company_id").await?);
            let partner_banks = pay
                .recs("commercial_partner_id")
                .await?
                .recs("bank_ids")
                .await?
                .filtered(|x| {
                    let pay_company_id = pay_company_id.clone();
                    Box::pin(async move {
                        // `x.company_id.id in (False, pay.company_id.id)`
                        let company_id = m2o_id_value(&x.recs("company_id").await?);
                        Ok(company_id == Value::Bool(false) || company_id.py_eq(&pay_company_id))
                    })
                })
                .await?
                .origin();
            if pay.get("payment_type").await? == v!("inbound") {
                pay.set("available_partner_bank_ids", Value::from_vec(ids_list_value_of(&company_banks))).await?;
                pay.set(
                    "available_return_partner_bank_ids",
                    Value::from_vec(ids_list_value_of(&partner_banks)),
                )
                .await?;
            } else {
                pay.set("available_partner_bank_ids", Value::from_vec(ids_list_value_of(&partner_banks))).await?;
                pay.set(
                    "available_return_partner_bank_ids",
                    Value::from_vec(ids_list_value_of(&company_banks)),
                )
                .await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_partner_bank_id(self)` (account_payment.py:619): the default
    /// partner_bank_id will be the first available on the partner.
    pub async fn _compute_partner_bank_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for pay in recs.iter() {
            let partner_bank = pay.recs("partner_bank_id").await?;
            let available = pay.recs("available_partner_bank_ids").await?;
            if !available.contains(&partner_bank)? {
                let first = available.slice(0, Some(1)).origin();
                pay.set("partner_bank_id", m2o_id_value(&first)).await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_return_partner_bank_id(self)` (account_payment.py:626).
    pub async fn _compute_return_partner_bank_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for pay in recs.iter() {
            let partner_bank = pay.recs("return_partner_bank_id").await?;
            let available = pay.recs("available_return_partner_bank_ids").await?;
            if !available.contains(&partner_bank)? {
                let first = available.slice(0, Some(1)).origin();
                pay.set("return_partner_bank_id", m2o_id_value(&first)).await?;
            }
        }
        Ok(Ret::None)
    }
}

/// Python `recordset.id in other.ids`: whether the first id of ``recs`` is
/// among the ids of ``other``.
fn id_in_ids(recs: &Records, ids: &[Id]) -> bool {
    match recs.ids().first() {
        Some(id) => ids.contains(id),
        None => false,
    }
}

odoo_orm::method! {
    /// `_compute_payment_method_line_id(self)` (account_payment.py:632):
    /// compute the 'payment_method_line_id' field.
    /// This field is not computed in '_compute_payment_method_line_fields'
    /// because it's a stored editable one.
    pub async fn _compute_payment_method_line_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for pay in recs.iter() {
            let available_payment_method_lines = pay.recs("available_payment_method_line_ids").await?;
            let available_ids = available_payment_method_lines.ids().to_vec();
            let inbound_payment_method = pay
                .recs("commercial_partner_id")
                .await?
                .recs("property_inbound_payment_method_line_id")
                .await?;
            let outbound_payment_method = pay
                .recs("commercial_partner_id")
                .await?
                .recs("property_outbound_payment_method_line_id")
                .await?;
            let payment_type = pay.get("payment_type").await?;
            if payment_type == v!("inbound") && id_in_ids(&inbound_payment_method, &available_ids) {
                pay.set("payment_method_line_id", m2o_id_value(&inbound_payment_method)).await?;
            } else if payment_type == v!("outbound") && id_in_ids(&outbound_payment_method, &available_ids) {
                pay.set("payment_method_line_id", m2o_id_value(&outbound_payment_method)).await?;
            } else {
                let current = pay.recs("payment_method_line_id").await?;
                if id_in_ids(&current, &available_ids) {
                    pay.set("payment_method_line_id", m2o_id_value(&current)).await?;
                } else if !available_payment_method_lines.is_empty() {
                    let first = available_payment_method_lines.slice(0, Some(1)).origin();
                    pay.set("payment_method_line_id", m2o_id_value(&first)).await?;
                } else {
                    pay.set("payment_method_line_id", Value::Bool(false)).await?;
                }
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_payment_method_line_fields(self)` (account_payment.py:652).
    pub async fn _compute_payment_method_line_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for pay in recs.iter() {
            let payment_type = pay.get("payment_type").await?;
            let available = ret_records(
                pay.recs("journal_id")
                    .await?
                    .call("_get_available_payment_method_lines", &[payment_type], &Object::new())
                    .await?,
                "account.journal._get_available_payment_method_lines",
            )?;
            pay.set(
                "available_payment_method_line_ids",
                Value::from_vec(ids_list_value_of(&available)),
            )
            .await?;
            let to_exclude = ret_value(
                pay.call("_get_payment_method_codes_to_exclude", &[], &Object::new()).await?,
                "_get_payment_method_codes_to_exclude",
            )?;
            if to_exclude.is_truthy() {
                let exclude: Vec<Value> = to_exclude.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
                let filtered = available
                    .filtered(|x| {
                        let exclude = exclude.clone();
                        Box::pin(async move {
                            let code = x.get("code").await?;
                            Ok(!exclude.iter().any(|item| item.py_eq(&code)))
                        })
                    })
                    .await?;
                pay.set(
                    "available_payment_method_line_ids",
                    Value::from_vec(ids_list_value_of(&filtered)),
                )
                .await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_available_journal_ids(self)` (account_payment.py:660):
    /// get all journals having at least one payment method for inbound/outbound
    /// depending on the payment_type.
    pub async fn _compute_available_journal_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let company = recs.env().company().await?;
        let domain = v!([
            v!("|"),
            v!(["company_id", "parent_of", m2o_id_value(&company)]),
            v!(["company_id", "child_of", m2o_id_value(&company)]),
            v!(["type", "in", v!(["bank", "cash", "credit"])]),
        ]);
        let journals = recs.model("account.journal").search(&domain, 0, None, None).await?;
        for pay in recs.iter() {
            let filtered = if pay.get("payment_type").await? == v!("inbound") {
                journals.filtered_field("inbound_payment_method_line_ids").await?
            } else {
                journals.filtered_field("outbound_payment_method_line_ids").await?
            };
            pay.set("available_journal_ids", Value::from_vec(ids_list_value_of(&filtered))).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_get_payment_method_codes_to_exclude(self)` (account_payment.py:676):
    /// can be overriden to exclude payment methods based on the payment
    /// characteristics.
    pub async fn _get_payment_method_codes_to_exclude(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        Ok(Ret::Value(v!([])))
    }
}

odoo_orm::method! {
    /// `_compute_currency_id(self)` (account_payment.py:682).
    pub async fn _compute_currency_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for pay in recs.iter() {
            let journal = pay.recs("journal_id").await?;
            let journal_currency = journal.recs("currency_id").await?;
            let currency = if journal_currency.is_empty() {
                journal.recs("company_id").await?.recs("currency_id").await?
            } else {
                journal_currency
            };
            pay.set("currency_id", m2o_id_value(&currency)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_outstanding_account_id(self)` (account_payment.py:687).
    pub async fn _compute_outstanding_account_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for pay in recs.iter() {
            let payment_account = pay.recs("payment_method_line_id").await?.recs("payment_account_id").await?;
            pay.set("outstanding_account_id", m2o_id_value(&payment_account)).await?;
        }
        Ok(Ret::None)
    }
}

/// The body of `_compute_destination_account_id()` for one partner type: the
/// default receivable/payable account of the partner, or the first one of the
/// company (Python L695-712).
async fn destination_account_for(pay: &Records, recs: &Records, account_type: &str) -> OdooResult<()> {
    let company = pay.recs("company_id").await?;
    let partner = pay.recs("commercial_partner_id").await?;
    let destination = if !partner.is_empty() {
        let property_field = if account_type == "asset_receivable" {
            "property_account_receivable_id"
        } else {
            "property_account_payable_id"
        };
        partner.with_company(&company).await?.recs(property_field).await?
    } else {
        let check = ret_value(
            recs.model("account.account")
                .call("_check_company_domain", &[rec_ids_value_of(&company)?], &Object::new())
                .await?,
            "account.account._check_company_domain",
        )?;
        let mut domain: Vec<Value> = check.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
        domain.push(Value::from_vec(vec![
            v!("account_type"),
            v!("="),
            Value::from(account_type),
        ]));
        recs.model("account.account")
            .with_company(&company)
            .await?
            .search(&Value::from_vec(domain), 0, Some(1), None)
            .await?
    };
    pay.set("destination_account_id", m2o_id_value(&destination)).await?;
    Ok(())
}

odoo_orm::method! {
    /// `_compute_destination_account_id(self)` (account_payment.py:692).
    pub async fn _compute_destination_account_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.set("destination_account_id", Value::Bool(false)).await?;
        for pay in recs.iter() {
            let partner_type = pay.get("partner_type").await?;
            if partner_type == v!("customer") {
                // Receive money from invoice or send money to refund it.
                destination_account_for(&pay, recs, "asset_receivable").await?;
            } else if partner_type == v!("supplier") {
                // Send money to pay a bill or receive money to refund it.
                destination_account_for(&pay, recs, "liability_payable").await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_qr_code(self)` (account_payment.py:716).
    pub async fn _compute_qr_code(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for pay in recs.iter() {
            let state = pay.get("state").await?;
            let partner_bank = pay.recs("partner_bank_id").await?;
            let payment_method_line_code = pay.recs("payment_method_line_id").await?.get("code").await?;
            let currency = pay.recs("currency_id").await?;
            if (state == v!("draft") || state == v!("paid"))
                && !partner_bank.is_empty()
                && partner_bank.get("allow_out_payment").await?.is_truthy()
                && payment_method_line_code == v!("manual")
                && pay.get("payment_type").await? == v!("outbound")
                && !currency.is_empty()
            {
                let qr_code = if !partner_bank.is_empty() {
                    into_value(
                        partner_bank
                            .call(
                                "build_qr_code_base64",
                                &[
                                    pay.get("amount").await?,
                                    pay.get("memo").await?,
                                    pay.get("memo").await?,
                                    rec_ids_value_of(&currency)?,
                                    rec_ids_value_of(&pay.recs("partner_id").await?)?,
                                ],
                                &Object::new(),
                            )
                            .await?,
                    )
                } else {
                    Value::Null
                };

                if qr_code.is_truthy() {
                    let txt = "Scan me with your banking app.";
                    pay.set(
                        "qr_code",
                        Value::from(format!(
                            "\n                        <br/>\n                        <img class=\"border border-dark rounded\" src=\"{qr_code}\"/>\n                        <br/>\n                        <strong class=\"text-center\">{txt}</strong>\n                        "
                        )),
                    )
                    .await?;
                    continue;
                }
            }

            pay.set("qr_code", Value::Null).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_stat_buttons_from_reconciliation(self)` (account_payment.py:743):
    /// retrieve the invoices reconciled to the payments through the
    /// reconciliation (account.partial.reconcile).
    pub async fn _compute_stat_buttons_from_reconciliation(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let stored_payments = recs.filtered_field("id").await?;
        if stored_payments.is_empty() {
            recs.set("reconciled_invoice_ids", Value::Bool(false)).await?;
            recs.set("reconciled_invoices_count", v!(0)).await?;
            recs.set("reconciled_invoices_type", Value::Bool(false)).await?;
            recs.set("reconciled_bill_ids", Value::Bool(false)).await?;
            recs.set("reconciled_bills_count", v!(0)).await?;
            recs.set("reconciled_statement_line_ids", Value::Bool(false)).await?;
            recs.set("reconciled_statement_lines_count", v!(0)).await?;
            return Ok(Ret::None);
        }

        recs.model("account.payment").flush_model(Some(&["move_id", "outstanding_account_id"])).await?;
        recs.model("account.move").flush_model(Some(&["move_type", "origin_payment_id", "statement_line_id"])).await?;
        recs.model("account.move.line").flush_model(Some(&["move_id", "account_id", "statement_line_id"])).await?;
        recs.model("account.partial.reconcile").flush_model(Some(&["debit_move_id", "credit_move_id"])).await?;

        let payment_ids = Value::Tuple(ids_list_value_of(&stored_payments));
        let cr = recs.env().cr();
        cr.execute(
            "
            SELECT
                payment.id,
                ARRAY_AGG(DISTINCT invoice.id) AS invoice_ids,
                invoice.move_type
            FROM account_payment payment
            JOIN account_move move ON move.id = payment.move_id
            JOIN account_move_line line ON line.move_id = move.id
            JOIN account_partial_reconcile part ON
                part.debit_move_id = line.id
                OR
                part.credit_move_id = line.id
            JOIN account_move_line counterpart_line ON
                part.debit_move_id = counterpart_line.id
                OR
                part.credit_move_id = counterpart_line.id
            JOIN account_move invoice ON invoice.id = counterpart_line.move_id
            JOIN account_account account ON account.id = line.account_id
            WHERE account.account_type IN ('asset_receivable', 'liability_payable')
                AND payment.id IN %s
                AND line.id != counterpart_line.id
                AND invoice.move_type in ('out_invoice', 'out_refund', 'in_invoice', 'in_refund', 'out_receipt', 'in_receipt')
            GROUP BY payment.id, invoice.move_type
        ",
            &[payment_ids.clone()],
        )
        .await?;
        let query_res = cr.dictfetchall().await?;

        for pay in recs.iter() {
            let invoice_ids = pay.recs("invoice_ids").await?;
            let sale_invoices = invoice_ids
                .filtered(|m| {
                    Box::pin(async move {
                        Ok(into_value(m.call("is_sale_document", &[v!(true)], &Object::new()).await?).is_truthy())
                    })
                })
                .await?;
            pay.set("reconciled_invoice_ids", Value::from_vec(ids_list_value_of(&sale_invoices))).await?;
            let purchase_invoices = invoice_ids
                .filtered(|m| {
                    Box::pin(async move {
                        Ok(into_value(m.call("is_purchase_document", &[v!(true)], &Object::new()).await?).is_truthy())
                    })
                })
                .await?;
            pay.set("reconciled_bill_ids", Value::from_vec(ids_list_value_of(&purchase_invoices))).await?;
        }

        let sale_types = ret_value(
            recs.model("account.move").call("get_sale_types", &[v!(true)], &Object::new()).await?,
            "account.move.get_sale_types",
        )?;
        for res in &query_res {
            let pay = recs.browse(ids_of_value(res.get("id").unwrap_or(&Value::Null)));
            let move_type = res.get("move_type").cloned().unwrap_or(Value::Bool(false));
            let invoice_ids = res
                .get("invoice_ids")
                .and_then(Value::as_slice)
                .map(<[Value]>::to_vec)
                .unwrap_or_default();
            let is_sale_type = sale_types
                .as_slice()
                .map(|items| items.iter().any(|item| item.py_eq(&move_type)))
                .unwrap_or(false);
            let browsed = recs.model("account.move").browse(ids_of_value(&Value::from_vec(invoice_ids)));
            if is_sale_type {
                let current = pay.recs("reconciled_invoice_ids").await?;
                pay.set(
                    "reconciled_invoice_ids",
                    Value::from_vec(ids_list_value_of(&(current | browsed))),
                )
                .await?;
            } else {
                let current = pay.recs("reconciled_bill_ids").await?;
                pay.set(
                    "reconciled_bill_ids",
                    Value::from_vec(ids_list_value_of(&(current | browsed))),
                )
                .await?;
            }
        }

        for pay in recs.iter() {
            let invoices = pay.recs("reconciled_invoice_ids").await?;
            pay.set("reconciled_invoices_count", Value::Int(invoices.len() as i64)).await?;
            let bills = pay.recs("reconciled_bill_ids").await?;
            pay.set("reconciled_bills_count", Value::Int(bills.len() as i64)).await?;
        }

        let sql = SQL::format(
            "
            SELECT
                payment.id,
                ARRAY_AGG(DISTINCT counterpart_line.statement_line_id) AS statement_line_ids
            FROM account_payment payment
            JOIN account_move move ON move.id = payment.move_id
            JOIN account_move_line line ON line.move_id = move.id
            JOIN account_account account ON account.id = line.account_id
            JOIN account_partial_reconcile part ON
                part.debit_move_id = line.id
                OR
                part.credit_move_id = line.id
            JOIN account_move_line counterpart_line ON
                part.debit_move_id = counterpart_line.id
                OR
                part.credit_move_id = counterpart_line.id
            WHERE account.id = payment.outstanding_account_id
                AND payment.id IN %s
                AND line.id != counterpart_line.id
                AND counterpart_line.statement_line_id IS NOT NULL
            GROUP BY payment.id
        ",
            [SqlArg::Value(payment_ids)],
        )?;
        let rows = recs.env().execute_query(&sql).await?;
        let mut statement_lines_by_payment: HashMap<i64, Vec<Value>> = HashMap::new();
        for row in rows {
            let payment_id = row
                .first()
                .and_then(Value::to_i64)
                .ok_or_else(|| OdooError::internal("the statement line query did not return payment ids"))?;
            let line_ids = row.get(1).and_then(Value::as_slice).map(<[Value]>::to_vec).unwrap_or_default();
            statement_lines_by_payment.insert(payment_id, line_ids);
        }

        for pay in recs.iter() {
            let pay_id = pay.id()?.as_i64();
            let statement_line_ids = pay_id
                .and_then(|id| statement_lines_by_payment.get(&id))
                .cloned()
                .unwrap_or_default();
            // Python: `pay.reconciled_statement_line_ids = [Command.set(statement_line_ids)]`
            pay.set(
                "reconciled_statement_line_ids",
                Value::from_vec(vec![Value::Tuple(vec![
                    v!(6),
                    v!(0),
                    Value::from_vec(statement_line_ids.clone()),
                ])]),
            )
            .await?;
            pay.set("reconciled_statement_lines_count", Value::Int(statement_line_ids.len() as i64)).await?;
            let move_types = pay.recs("reconciled_invoice_ids").await?.mapped("move_type").await?;
            let is_credit_note = move_types.len() == 1
                && pay.recs("reconciled_invoice_ids").await?.at(0)?.get("move_type").await? == v!("out_refund");
            if is_credit_note {
                pay.set("reconciled_invoices_type", v!("credit_note")).await?;
            } else {
                pay.set("reconciled_invoices_type", v!("invoice")).await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_payment_receipt_title(self)` (account_payment.py:838).
    pub async fn _compute_payment_receipt_title(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for pay in recs.iter() {
            let mut title = recs.env().translate("Payment Receipt").await?;
            let payment_type = pay.get("payment_type").await?;
            let partner_type = pay.get("partner_type").await?;
            if payment_type == v!("outbound") && partner_type == v!("supplier") {
                title = recs.env().translate("Remittance Advice").await?;
            } else if (payment_type == v!("outbound") && partner_type == v!("customer"))
                || (payment_type == v!("inbound") && partner_type == v!("supplier"))
            {
                title = recs.env().translate("Refund Confirmation").await?;
            }
            pay.set("payment_receipt_title", Value::from(title)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_duplicate_payment_ids(self)` (account_payment.py:847):
    /// retrieve move ids with same partner_id, amount and date as the current
    /// payment.
    pub async fn _compute_duplicate_payment_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let payment_to_duplicate_move = fetch_duplicate_reference_impl(recs, &v!(["draft", "paid"])).await?;
        for payment in recs.iter() {
            // Uses payment._origin.id to handle records in edition/existing
            // records and 0 for new records
            let origin_id = origin_id_of(&payment);
            let duplicates = match origin_id {
                Some(id) => payment_to_duplicate_move
                    .iter()
                    .find(|(payment_id, _)| *payment_id == id)
                    .map(|(_, duplicates)| duplicates.clone()),
                None => None,
            };
            let duplicates = duplicates.unwrap_or_else(|| recs.model("account.payment"));
            payment
                .set("duplicate_payment_ids", Value::from_vec(ids_list_value_of(&duplicates)))
                .await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_alerts(self)` (account_payment.py:855): TO OVERRIDE.
    pub async fn _compute_alerts(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.set("alerts", Value::Object(Object::new())).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_search_reconciled_invoice_ids(self, operator, value)` (account_payment.py:859).
    pub async fn _search_reconciled_invoice_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        if operator != "in" && operator != "=" {
            // Python: `return NotImplemented` — the search machinery raises
            // when a search helper returns it.
            return Err(OdooError::internal(format!(
                "Invalid operator {operator} for _search_reconciled_invoice_ids"
            )));
        }
        let moves = recs.model("account.move").browse(ids_of_value(&value));
        let invoices = moves
            .filtered(|m| {
                Box::pin(async move {
                    Ok(into_value(m.call("is_invoice", &[v!(true)], &Object::new()).await?).is_truthy())
                })
            })
            .await?;
        let payments = invoices.recs("reconciled_payment_ids").await?;
        Ok(Ret::Value(Value::from_vec(vec![Value::from_vec(vec![
            v!("id"),
            v!("in"),
            Value::from_vec(ids_list_value_of(&payments)),
        ])])))
    }
}

odoo_orm::method! {
    /// `_fetch_duplicate_reference(self, matching_states=('draft', 'paid'))`
    /// (account_payment.py:865): retrieve move ids for possible duplicates of
    /// payments. Duplicates moves:
    /// - Have the same partner_id, amount and date as the payment
    /// - Are not reconciled
    /// - Represent a credit in the same account receivable or a debit in the
    ///   same account payable as the payment, or
    /// - Represent a credit in outstanding receipts or debit in outstanding
    ///   payments, so bank statement lines with an outstanding counterpart can
    ///   be matched, or
    /// - Are in the suspense account
    ///
    /// The dynamic-call form returns `{payment_id: [duplicate_payment_ids]}`.
    pub async fn _fetch_duplicate_reference(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let matching_states: Option<Vec<String>> = p.opt("matching_states")?;
        p.done()?;
        let states = match &matching_states {
            Some(states) => Value::from_vec(states.iter().map(Value::from).collect::<Vec<_>>()),
            None => v!(["draft", "paid"]),
        };
        let duplicates = fetch_duplicate_reference_impl(recs, &states).await?;
        let mut result = Object::new();
        for (payment_id, duplicate_recs) in duplicates {
            result.insert(payment_id.to_string(), Value::from_vec(ids_list_value_of(&duplicate_recs)));
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}
