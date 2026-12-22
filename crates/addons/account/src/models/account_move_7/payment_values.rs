//! The portal payment values of `AccountMove`
//! (`odoo/addons/account/models/account_move.py` lines 7470-7576): the values
//! the payment portal page shows for one invoice.
//!
//! The installment dicts come from `_get_installments_data`
//! (account_move.py:7465, unit account-mdl-account_move_6). A recordset cannot
//! travel through a dynamic call (contract §14): the port's `line` key carries
//! the ids of the installment line, which this module browses back.

use odoo::prelude::*;
use odoo_orm::fields_temporal::date_context_today;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::helpers::{call_value, ids_value, recs_of_value};

/// One entry of `_get_installments_data()`: a `Value::Object`. The `KeyError`
/// a missing key raises in Python becomes an internal error.
fn installment_field<'a>(installment: &'a Value, key: &str) -> OdooResult<&'a Value> {
    installment
        .as_object()
        .and_then(|object| object.get(key))
        .ok_or_else(|| OdooError::internal(format!("KeyError: {key:?}")))
}

/// `installment['type'] == type_` for one installment dict.
fn installment_type_is(installment: &Value, type_: &str) -> OdooResult<bool> {
    Ok(installment_field(installment, "type")?.py_eq(&Value::from(type_)))
}

method! {
    /// `_get_invoice_next_payment_values(self, custom_amount=None)`
    /// (account_move.py:7470): the values the payment portal shows for this
    /// invoice: the next installment to pay, its reference and due date, and
    /// the early-payment-discount information when there is one.
    pub async fn _get_invoice_next_payment_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let custom_amount: Option<f64> = p.opt("custom_amount")?;
        p.done()?;
        recs.ensure_one()?;

        let term_lines = recs
            .recs("line_ids")
            .await?
            .filtered(|line| {
                Box::pin(async move { Ok(line.get("display_type").await? == v!("payment_term")) })
            })
            .await?;
        if term_lines.is_empty() {
            return Ok(Ret::Value(Value::Object(Object::new())));
        }

        // unreconciled_paid_amount = sum(payment.currency_id._convert(
        //     payment.amount, self.currency_id, self.company_id, payment.date)
        //     for payment in self.sudo().reconciled_payment_ids.filtered(...))
        let currency = recs.recs("currency_id").await?;
        let company = recs.recs("company_id").await?;
        let paid_payments = recs
            .sudo(true)
            .recs("reconciled_payment_ids")
            .await?
            .filtered(|payment| {
                Box::pin(async move {
                    let is_reconciled = payment.get("is_reconciled").await?;
                    let is_matched = payment.get("is_matched").await?;
                    let state = payment.get("state").await?;
                    Ok(!is_reconciled.is_truthy() && !is_matched.is_truthy() && state == v!("paid"))
                })
            })
            .await?;
        let mut unreconciled_paid_amount = 0.0;
        for payment in paid_payments.iter() {
            let amount = payment.get("amount").await?.to_f64().unwrap_or(0.0);
            let date = payment.get("date").await?;
            let converted = call_value(
                recs
                    .model("res.currency")
                    .call(
                        "_convert",
                        &[Value::from(amount), ids_value(&currency), ids_value(&company), date],
                        &Object::new(),
                    )
                    .await?,
            );
            unreconciled_paid_amount += converted.to_f64().unwrap_or(0.0);
        }

        let installments = call_value(
            term_lines.call("_get_installments_data", &[], &Object::new()).await?,
        )
        .as_slice()
        .map(<[Value]>::to_vec)
        .unwrap_or_default();
        let mut not_reconciled_installments: Vec<Value> = Vec::new();
        for installment in &installments {
            if !installment_field(installment, "reconciled")?.is_truthy() {
                not_reconciled_installments.push(installment.clone());
            }
        }
        let mut overdue_installments: Vec<Value> = Vec::new();
        for installment in &not_reconciled_installments {
            if installment_type_is(installment, "overdue")? {
                overdue_installments.push(installment.clone());
            }
        }
        // Early payment discounts can only have one installment at most
        let mut epd_installment = Value::Object(Object::new());
        for installment in &installments {
            if installment_type_is(installment, "early_payment_discount")? {
                epd_installment = installment.clone();
                break;
            }
        }
        let show_installments = installments.len() > 1;
        let mut additional_info = Object::new();

        // the amount_residual / amount_total / name reads shared by the branches
        let amount_residual = recs.get("amount_residual").await?.to_f64().unwrap_or(0.0);
        let amount_total = recs.get("amount_total").await?.to_f64().unwrap_or(0.0);
        let move_name = recs.get("name").await?;

        let installment_state: Value;
        let amount_due: f64;
        let next_amount_to_pay: f64;
        let next_payment_reference: Value;
        let next_due_date: Value;

        if show_installments && !overdue_installments.is_empty() {
            installment_state = v!("overdue");
            amount_due = amount_residual;
            next_amount_to_pay = overdue_installments
                .iter()
                .map(|x| {
                    installment_field(x, "amount_residual_currency_unsigned")
                        .ok()
                        .and_then(Value::to_f64)
                        .unwrap_or(0.0)
                })
                .sum();
            let number = installment_field(&overdue_installments[0], "number")?.to_string();
            next_payment_reference = Value::from(format!("{}-{number}", move_name.to_string()));
            next_due_date = installment_field(&overdue_installments[0], "date_maturity")?.clone();
        } else if show_installments && !not_reconciled_installments.is_empty() {
            installment_state = v!("next");
            amount_due = amount_residual;
            next_amount_to_pay = installment_field(
                &not_reconciled_installments[0],
                "amount_residual_currency_unsigned",
            )?
            .to_f64()
            .unwrap_or(0.0);
            let number = installment_field(&not_reconciled_installments[0], "number")?.to_string();
            next_payment_reference = Value::from(format!("{}-{number}", move_name.to_string()));
            next_due_date =
                installment_field(&not_reconciled_installments[0], "date_maturity")?.clone();
        } else if epd_installment.is_truthy() {
            installment_state = v!("epd");
            amount_due = installment_field(&epd_installment, "amount_residual_currency_unsigned")?
                .to_f64()
                .unwrap_or(0.0);
            next_amount_to_pay = amount_residual;
            next_payment_reference = move_name.clone();
            next_due_date = installment_field(&epd_installment, "date_maturity")?.clone();

            let epd_line = recs_of_value(
                installment_field(&epd_installment, "line")?,
                &recs.model("account.move.line"),
            );
            let today = date_context_today(recs, None).await?;
            let discount_date = match epd_line.get("discount_date").await?.as_date() {
                Some(date) => date,
                None => today,
            };
            let discount_amount_currency =
                installment_field(&epd_installment, "discount_amount_currency")?.clone();
            // should never be lower than 0 since epd is valid
            let days_left = (discount_date - today).num_days().max(0);
            let formatted_discount = call_value(
                currency
                    .call("format", &[discount_amount_currency.clone()], &Object::new())
                    .await?,
            )
            .to_string();
            let discount_msg = if days_left > 0 {
                format!("Discount of {formatted_discount} if paid within {days_left} days")
            } else {
                format!("Discount of {formatted_discount} if paid today")
            };

            additional_info.insert("epd_discount_amount_currency".to_string(), discount_amount_currency);
            additional_info.insert(
                "epd_discount_amount".to_string(),
                installment_field(&epd_installment, "discount_amount")?.clone(),
            );
            // fields.Date.to_string(discount_date)
            additional_info.insert(
                "discount_date".to_string(),
                Value::from(discount_date.to_string()),
            );
            additional_info.insert("epd_days_left".to_string(), Value::Int(days_left));
            // the installment line travels as its ids (contract §14)
            additional_info.insert("epd_line".to_string(), ids_value(&epd_line));
            additional_info.insert("epd_discount_msg".to_string(), Value::from(discount_msg));
        } else {
            installment_state = Value::Null;
            amount_due = amount_residual - unreconciled_paid_amount;
            next_amount_to_pay = amount_residual - unreconciled_paid_amount;
            next_payment_reference = move_name.clone();
            next_due_date = recs.get("invoice_date_due").await?;
        }

        let mut installment_state = installment_state;
        let mut next_amount_to_pay = next_amount_to_pay;
        let mut next_payment_reference = next_payment_reference;
        let mut next_due_date = next_due_date;
        if let Some(custom_amount) = custom_amount {
            let is_custom_amount_same_as_next_amount = call_value(
                currency
                    .call("is_zero", &[Value::from(custom_amount - next_amount_to_pay)], &Object::new())
                    .await?,
            )
            .is_truthy();
            let is_custom_amount_same_as_epd_discounted_amount = installment_state == v!("epd")
                && call_value(
                    currency
                        .call("is_zero", &[Value::from(custom_amount - amount_due)], &Object::new())
                        .await?,
                )
                .is_truthy();
            if !is_custom_amount_same_as_next_amount && !is_custom_amount_same_as_epd_discounted_amount {
                installment_state = v!("next");
                next_amount_to_pay = custom_amount;
                next_payment_reference = move_name;
                // Python raises IndexError when there is no installment at all
                next_due_date = installments
                    .first()
                    .ok_or_else(|| OdooError::internal("IndexError: list index out of range"))?
                    .as_object()
                    .and_then(|object| object.get("date_maturity"))
                    .cloned()
                    .ok_or_else(|| OdooError::internal("KeyError: 'date_maturity'"))?;
            }
        }

        let mut result = Object::new();
        result.insert("payment_state".to_string(), recs.get("payment_state").await?);
        result.insert("installment_state".to_string(), installment_state);
        result.insert("next_amount_to_pay".to_string(), Value::from(next_amount_to_pay));
        result.insert("next_payment_reference".to_string(), next_payment_reference);
        result.insert("amount_paid".to_string(), Value::from(amount_total - amount_residual));
        result.insert("amount_due".to_string(), Value::from(amount_due));
        result.insert("next_due_date".to_string(), next_due_date);
        result.insert("due_date".to_string(), recs.get("invoice_date_due").await?);
        result.insert(
            "not_reconciled_installments".to_string(),
            Value::from_vec(not_reconciled_installments.iter().cloned()),
        );
        result.insert(
            "is_last_installment".to_string(),
            Value::from(not_reconciled_installments.len() == 1),
        );
        result.insert("unreconciled_paid_amount".to_string(), Value::from(unreconciled_paid_amount));
        for (key, value) in additional_info {
            result.insert(key, value);
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

method! {
    /// `_get_invoice_portal_extra_values(self, custom_amount=None)`
    /// (account_move.py:7570): the rendering values of the portal payment
    /// page. The `invoice` and `currency` recordsets travel as their ids
    /// (contract §14; see the status file).
    pub async fn _get_invoice_portal_extra_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let custom_amount: Option<f64> = p.opt("custom_amount")?;
        p.done()?;
        recs.ensure_one()?;

        let next_payment_values = call_value(
            recs
                .call(
                    "_get_invoice_next_payment_values",
                    &[],
                    &vals! {"custom_amount": match custom_amount {
                        Some(amount) => Value::from(amount),
                        None => Value::Null,
                    }},
                )
                .await?,
        );
        let mut result = next_payment_values.as_object().cloned().unwrap_or_default();
        result.insert("invoice".to_string(), ids_value(recs));
        result.insert("currency".to_string(), ids_value(&recs.recs("currency_id").await?));
        Ok(Ret::Value(Value::Object(result)))
    }
}
