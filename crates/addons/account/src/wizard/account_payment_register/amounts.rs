//! Port of `odoo/addons/account/wizard/account_payment_register.py`, the
//! amount computations: `_convert_to_wizard_currency` (line 631),
//! `_get_total_amounts_to_pay` (line 662), the onchanges and the amount /
//! installments-mode / payment-difference computes
//! (unit account-wiz-account_payment_register).

use chrono::NaiveDate;
use odoo::prelude::*;

use odoo_orm::fields_temporal::date_context_today;
use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;

use super::{
    batches_of_value, currency_compare_amounts, currency_convert, currency_is_zero, get_batches,
    ids_of_value, m2o_id_value, rec_ids_value_of, ret_f64, ret_value, total_amounts_to_pay,
};

/// The installment dicts travel as `Value::Object`s (`'line'` carries an id).
fn installment_line(recs: &Records, object: &Object) -> OdooResult<Records> {
    Ok(recs
        .model("account.move.line")
        .browse(ids_of_value(object.get("line").unwrap_or(&Value::Bool(false)))))
}

fn installment_f64(object: &Object, key: &str) -> OdooResult<f64> {
    object
        .get(key)
        .and_then(Value::to_f64)
        .ok_or_else(|| OdooError::internal(format!("an installment carries no float '{key}'")))
}

/// The buttons of `_compute_installments_switch_values` (Python inserts
/// `markupsafe.Markup` values through `%(btn_start)s` / `%(btn_end)s`).
const BTN_START: &str = "<span class=\"installments_switch_button btn btn-link p-0 align-baseline\">";
const BTN_END: &str = "</span>";

/// Substitute the two named placeholders of an installments-switch message.
fn substitute_buttons(line: &str) -> String {
    line.replace("%(btn_start)s", BTN_START).replace("%(btn_end)s", BTN_END)
}

/// Python `markupsafe.Markup('<br/>').join(html_lines)`.
fn join_html(lines: &[String]) -> String {
    lines.join("<br/>")
}

odoo_orm::method! {
    /// `_convert_to_wizard_currency(self, installments)` (account_payment_register.py:631).
    /// The installments travel as dicts whose `'line'` is an id (a `Records`
    /// cannot travel in a `Value`).
    pub async fn _convert_to_wizard_currency(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let installments: Value = p.get("installments", Value::Bool(false))?;
        p.done()?;
        recs.ensure_one()?;
        // total_per_currency = defaultdict(...): keyed by the line currency.
        let empty = Vec::new();
        let mut total_per_currency: Vec<(Records, (f64, f64))> = Vec::new();
        for installment in installments.as_slice().unwrap_or(&empty) {
            let object = installment
                .as_object()
                .ok_or_else(|| OdooError::internal("_convert_to_wizard_currency: an installment is not a dict"))?;
            let line = installment_line(recs, object)?;
            let currency = line.recs("currency_id").await?;
            let amounts = (
                installment_f64(object, "amount_residual")?,
                installment_f64(object, "amount_residual_currency")?,
            );
            match total_per_currency.iter_mut().find(|(key, _)| *key == currency) {
                Some((_, totals)) => {
                    totals.0 += amounts.0;
                    totals.1 += amounts.1;
                }
                None => total_per_currency.push((currency, amounts)),
            }
        }

        let wizard_curr = recs.recs("currency_id").await?;
        let comp_curr = recs.recs("company_currency_id").await?;
        let company = recs.recs("company_id").await?;
        let payment_date = recs.get("payment_date").await?;
        let mut total_amount = 0.0f64;
        for (currency, (amount_residual, amount_residual_currency)) in total_per_currency {
            if currency == wizard_curr {
                // Same currency
                total_amount += amount_residual_currency;
            } else if currency != comp_curr && wizard_curr == comp_curr {
                // Foreign currency on source line but the company currency one on the opposite line.
                total_amount += currency_convert(
                    &currency,
                    amount_residual_currency,
                    &comp_curr,
                    Some(&company),
                    &payment_date,
                )
                .await?;
            } else if currency == comp_curr && wizard_curr != comp_curr {
                // Company currency on source line but a foreign currency one on the opposite line.
                total_amount +=
                    currency_convert(&comp_curr, amount_residual, &wizard_curr, Some(&company), &payment_date)
                        .await?;
            } else {
                // Foreign currency on payment different than the one set on the journal entries.
                total_amount +=
                    currency_convert(&comp_curr, amount_residual, &wizard_curr, Some(&company), &payment_date)
                        .await?;
            }
        }
        Ok(Ret::Value(Value::from(total_amount)))
    }
}

odoo_orm::method! {
    /// `_get_total_amounts_to_pay(self, batch_results)` (account_payment_register.py:662).
    /// The batches travel serialized (`lines` as ids); the returned dict
    /// carries `'lines'` as ids too.
    pub async fn _get_total_amounts_to_pay(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let batch_results_value: Value = p.get("batch_results", Value::Bool(false))?;
        p.done()?;
        recs.ensure_one()?;
        let _batch_results = batches_of_value(recs, &batch_results_value)?;
        let next_payment_date = ret_value(
            recs.call("_get_next_payment_date_in_context", &[], &Object::new()).await?,
            "_get_next_payment_date_in_context",
        )?;
        let mut amount_per_line_common: Vec<Value> = Vec::new();
        let mut amount_per_line_by_default: Vec<Value> = Vec::new();
        let mut amount_per_line_full_amount: Vec<Value> = Vec::new();
        let mut amount_per_line_for_difference: Vec<Value> = Vec::new();
        let mut epd_applied = false;
        let mut first_installment_mode = Value::Bool(false);
        let mut all_lines = recs.model("account.move.line");
        for batch_result in _batch_results.iter() {
            all_lines = all_lines.union_one(&batch_result.lines)?;
        }
        // all_lines.sorted(key=lambda line: (line.move_id, line.date_maturity or date.max))
        let all_lines = all_lines
            .sorted_by(
                |line| {
                    Box::pin(async move {
                        let move_id = line.get("move_id").await?;
                        let maturity = line.get("date_maturity").await?;
                        let date = if maturity.is_truthy() { maturity } else { Value::Date(NaiveDate::MAX) };
                        Ok(Value::Tuple(vec![move_id, date]))
                    })
                },
                false,
            )
            .await?;
        for (_, (_, lines)) in all_lines.grouped_field("move_id").await? {
            let installments_value = ret_value(
                lines
                    .call(
                        "_get_installments_data",
                        &[],
                        &vals! {
                            "payment_currency": m2o_id_value(&recs.recs("currency_id").await?),
                            "payment_date": recs.get("payment_date").await?,
                            "next_payment_date": next_payment_date.clone(),
                        },
                    )
                    .await?,
                "lines._get_installments_data",
            )?;
            let mut last_installment_mode = Value::Bool(false);
            for installment in installments_value.as_slice().unwrap_or(&Vec::new()) {
                let object = installment
                    .as_object()
                    .ok_or_else(|| OdooError::internal("_get_installments_data: an installment is not a dict"))?;
                let line = installment_line(recs, object)?;
                let installment_type = object.get("type").cloned().unwrap_or(Value::Bool(false));
                if installment_type == v!("early_payment_discount") {
                    epd_applied = true;
                    amount_per_line_by_default.push(installment.clone());
                    let mut for_difference = object.clone();
                    for_difference
                        .insert("amount_residual_currency".to_string(), line.get("amount_residual_currency").await?);
                    for_difference.insert("amount_residual".to_string(), line.get("amount_residual").await?);
                    amount_per_line_for_difference.push(Value::Object(for_difference));
                    continue;
                }

                // Installments.
                // In case of overdue, all of them are sum as a default amount to be paid.
                // The next installment is added for the difference.
                let display_type = line.get("display_type").await?;
                let is_installment = display_type == v!("payment_term")
                    && matches!(installment_type.as_str(), Some("overdue") | Some("next") | Some("before_date"));
                if is_installment {
                    if installment_type == v!("overdue") {
                        amount_per_line_common.push(installment.clone());
                    } else if installment_type == v!("before_date") {
                        amount_per_line_common.push(installment.clone());
                        first_installment_mode = v!("before_date");
                    } else if installment_type == v!("next") {
                        if last_installment_mode == v!("next")
                            || last_installment_mode == v!("overdue")
                            || last_installment_mode == v!("before_date")
                        {
                            amount_per_line_full_amount.push(installment.clone());
                        } else if !last_installment_mode.is_truthy() {
                            amount_per_line_common.push(installment.clone());
                            // if we have several moves and one of them has as first installment, a 'next', we want
                            // the whole batches to have a mode of 'next', overriding an 'overdue' on another move
                            first_installment_mode = v!("next");
                        }
                    }
                    last_installment_mode = installment_type.clone();
                    if !first_installment_mode.is_truthy() {
                        first_installment_mode = last_installment_mode.clone();
                    }
                    continue;
                }

                amount_per_line_common.push(installment.clone());
            }
        }

        let common = ret_f64(
            recs.call("_convert_to_wizard_currency", &[Value::from_vec(amount_per_line_common.clone())], &Object::new())
                .await?,
            "_convert_to_wizard_currency",
        )?;
        let by_default = ret_f64(
            recs.call("_convert_to_wizard_currency", &[Value::from_vec(amount_per_line_by_default.clone())], &Object::new())
                .await?,
            "_convert_to_wizard_currency",
        )?;
        let for_difference = ret_f64(
            recs.call("_convert_to_wizard_currency", &[Value::from_vec(amount_per_line_for_difference.clone())], &Object::new())
                .await?,
            "_convert_to_wizard_currency",
        )?;
        let full_amount = ret_f64(
            recs.call("_convert_to_wizard_currency", &[Value::from_vec(amount_per_line_full_amount.clone())], &Object::new())
                .await?,
            "_convert_to_wizard_currency",
        )?;

        let mut lines = recs.model("account.move.line");
        for value in amount_per_line_common.into_iter().chain(amount_per_line_by_default) {
            let object = value
                .as_object()
                .ok_or_else(|| OdooError::internal("an installment is not a dict"))?;
            lines = lines.union_one(&installment_line(recs, object)?)?;
        }

        let mut result = Object::new();
        // default amount shown in the wizard (different from full for installments)
        result.insert("amount_by_default".to_string(), Value::from((common + by_default).abs()));
        result.insert("full_amount".to_string(), Value::from((common + by_default + full_amount).abs()));
        // for_difference is used to compute the difference for the Early Payment Discount
        result.insert("amount_for_difference".to_string(), Value::from((common + for_difference).abs()));
        result.insert(
            "full_amount_for_difference".to_string(),
            Value::from((common + for_difference + full_amount).abs()),
        );
        result.insert("epd_applied".to_string(), Value::from(epd_applied));
        result.insert("installment_mode".to_string(), first_installment_mode);
        result.insert("lines".to_string(), rec_ids_value_of(&lines)?);
        Ok(Ret::Value(Value::Object(result)))
    }
}

odoo_orm::method! {
    /// `_onchange_amount(self)` (account_payment_register.py:738).
    pub async fn _onchange_amount(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let currency = recs.recs("currency_id").await?;
        if !recs.get("can_edit_wizard").await?.is_truthy() || currency.is_empty() {
            return Ok(Ret::None);
        }

        let batches = get_batches(recs).await?;
        let total_amount_values = total_amounts_to_pay(recs, &batches).await?;
        let amount = recs
            .get("amount")
            .await?
            .to_f64()
            .ok_or_else(|| OdooError::internal("the wizard amount is not a float"))?;
        // all(not self.currency_id.is_zero(self.amount - total_amount_values[amount_field]) ...)
        let mut is_custom_user_amount = true;
        for amount_field in ["amount_by_default", "amount_for_difference", "full_amount", "full_amount_for_difference"] {
            let total = match amount_field {
                "amount_by_default" => total_amount_values.amount_by_default,
                "amount_for_difference" => total_amount_values.amount_for_difference,
                "full_amount" => total_amount_values.full_amount,
                _ => total_amount_values.full_amount_for_difference,
            };
            if currency_is_zero(&currency, amount - total).await? {
                is_custom_user_amount = false;
                break;
            }
        }
        if is_custom_user_amount {
            recs.set("custom_user_amount", Value::from(amount)).await?;
            recs.set("custom_user_currency_id", m2o_id_value(&currency)).await?;
        } else {
            recs.set("custom_user_amount", Value::Null).await?;
            recs.set("custom_user_currency_id", Value::Null).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_onchange_currency_id(self)` (account_payment_register.py:755).
    pub async fn _onchange_currency_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let currency = recs.recs("currency_id").await?;
        let payment_date = recs.get("payment_date").await?;
        let custom_user_amount = recs.get("custom_user_amount").await?;
        if !recs.get("can_edit_wizard").await?.is_truthy()
            || currency.is_empty()
            || !payment_date.is_truthy()
            || !custom_user_amount.is_truthy()
        {
            return Ok(Ret::None);
        }

        if custom_user_amount.is_truthy() {
            let custom_user_currency = recs.recs("custom_user_currency_id").await?;
            let company = recs.recs("company_id").await?;
            let converted = currency_convert(
                &custom_user_currency,
                custom_user_amount
                    .to_f64()
                    .ok_or_else(|| OdooError::internal("custom_user_amount is not a float"))?,
                &currency,
                Some(&company),
                &payment_date,
            )
            .await?;
            recs.set("custom_user_amount", Value::from(converted)).await?;
            recs.set("amount", Value::from(converted)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_onchange_payment_date(self)` (account_payment_register.py:768).
    pub async fn _onchange_payment_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let currency = recs.recs("currency_id").await?;
        let payment_date = recs.get("payment_date").await?;
        let custom_user_amount = recs.get("custom_user_amount").await?;
        if !recs.get("can_edit_wizard").await?.is_truthy()
            || currency.is_empty()
            || !payment_date.is_truthy()
            || !custom_user_amount.is_truthy()
        {
            return Ok(Ret::None);
        }

        recs.set("amount", custom_user_amount).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_amount(self)` (account_payment_register.py:775).
    pub async fn _compute_amount(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let custom_user_amount = wizard.get("custom_user_amount").await?.is_truthy();
            if wizard.recs("journal_id").await?.is_empty()
                || wizard.recs("currency_id").await?.is_empty()
                || !wizard.get("payment_date").await?.is_truthy()
                || custom_user_amount
            {
                let amount = wizard.get("amount").await?;
                wizard.set("amount", amount).await?;
            } else {
                let batches = get_batches(&wizard).await?;
                let total_amount_values = total_amounts_to_pay(&wizard, &batches).await?;
                if total_amount_values.epd_applied {
                    wizard.set("amount", Value::from(total_amount_values.amount_by_default)).await?;
                } else {
                    let unreconciled = wizard
                        .get("unreconciled_paid_amount")
                        .await?
                        .to_f64()
                        .unwrap_or(0.0);
                    wizard
                        .set(
                            "amount",
                            Value::from((total_amount_values.amount_by_default - unreconciled).max(0.0)),
                        )
                        .await?;
                }
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_installments_mode(self)` (account_payment_register.py:787).
    pub async fn _compute_installments_mode(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let currency = wizard.recs("currency_id").await?;
            if wizard.recs("journal_id").await?.is_empty() || currency.is_empty() {
                let installments_mode = wizard.get("installments_mode").await?;
                wizard.set("installments_mode", installments_mode).await?;
            } else {
                let batches = get_batches(&wizard).await?;
                let total_amount_values = total_amounts_to_pay(&wizard, &batches).await?;
                let amount = wizard
                    .get("amount")
                    .await?
                    .to_f64()
                    .ok_or_else(|| OdooError::internal("the wizard amount is not a float"))?;
                if currency_compare_amounts(&currency, amount, total_amount_values.full_amount).await? == 0.0 {
                    wizard.set("installments_mode", v!("full")).await?;
                } else if currency_compare_amounts(&currency, amount, total_amount_values.amount_by_default).await?
                    == 0.0
                {
                    wizard.set("installments_mode", total_amount_values.installment_mode).await?;
                } else {
                    wizard.set("installments_mode", v!("full")).await?;
                }
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_installments_switch_values(self)` (account_payment_register.py:801).
    pub async fn _compute_installments_switch_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let currency = wizard.recs("currency_id").await?;
            if wizard.recs("journal_id").await?.is_empty() || currency.is_empty() {
                let switch_amount = wizard.get("installments_switch_amount").await?;
                wizard.set("installments_switch_amount", switch_amount).await?;
                let switch_html = wizard.get("installments_switch_html").await?;
                wizard.set("installments_switch_html", switch_html).await?;
            } else {
                let batches = get_batches(&wizard).await?;
                let total_amount_values = total_amounts_to_pay(&wizard, &batches).await?;
                let amount = wizard
                    .get("amount")
                    .await?
                    .to_f64()
                    .ok_or_else(|| OdooError::internal("the wizard amount is not a float"))?;
                let installments_mode = wizard.get("installments_mode").await?;
                let mut html_lines: Vec<String> = Vec::new();
                if installments_mode == v!("full") {
                    let is_full_match = currency_is_zero(&currency, total_amount_values.full_amount - amount).await?
                        && currency_is_zero(&currency, total_amount_values.full_amount - total_amount_values.amount_by_default)
                            .await?;
                    wizard
                        .set(
                            "installments_switch_amount",
                            Value::from(if is_full_match { 0.0 } else { total_amount_values.amount_by_default }),
                        )
                        .await?;
                    if !is_full_match && !currency_is_zero(&currency, amount).await? {
                        let switch_message = if total_amount_values.epd_applied {
                            "Consider paying the %(btn_start)searly payment discount%(btn_end)s instead."
                        } else {
                            "Consider paying in %(btn_start)sinstallments%(btn_end)s instead."
                        };
                        html_lines.push("This is the full amount.".to_string());
                        html_lines.push(substitute_buttons(switch_message));
                    }
                } else if installments_mode == v!("overdue") {
                    wizard.set("installments_switch_amount", Value::from(total_amount_values.full_amount)).await?;
                    html_lines.push("This is the overdue amount.".to_string());
                    html_lines.push(substitute_buttons("Consider paying the %(btn_start)sfull amount%(btn_end)s."));
                } else if installments_mode == v!("before_date") {
                    wizard.set("installments_switch_amount", Value::from(total_amount_values.full_amount)).await?;
                    let next_payment_date = ret_value(
                        wizard.call("_get_next_payment_date_in_context", &[], &Object::new()).await?,
                        "_get_next_payment_date_in_context",
                    )?;
                    let next_payment_date = if next_payment_date.is_truthy() {
                        next_payment_date
                    } else {
                        Value::from(date_context_today(&wizard, None).await?)
                    };
                    let date = next_payment_date
                        .as_date()
                        .map(|date| date.format("%Y-%m-%d").to_string())
                        .unwrap_or_default();
                    html_lines.push(format!("Total for the installments before {date}."));
                    html_lines.push(substitute_buttons("Consider paying the %(btn_start)sfull amount%(btn_end)s."));
                } else if installments_mode == v!("next") {
                    wizard.set("installments_switch_amount", Value::from(total_amount_values.full_amount)).await?;
                    html_lines.push("This is the next unreconciled installment.".to_string());
                    html_lines.push(substitute_buttons("Consider paying the %(btn_start)sfull amount%(btn_end)s."));
                } else {
                    let switch_amount = wizard.get("installments_switch_amount").await?;
                    wizard.set("installments_switch_amount", switch_amount).await?;
                }

                if wizard.get("custom_user_amount").await?.is_truthy() {
                    wizard.set("installments_switch_html", Value::Null).await?;
                } else {
                    wizard.set("installments_switch_html", Value::from(join_html(&html_lines))).await?;
                }
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_early_payment_discount_mode(self)` (account_payment_register.py:856).
    pub async fn _compute_early_payment_discount_mode(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let currency = wizard.recs("currency_id").await?;
            let payment_date = wizard.get("payment_date").await?;
            if wizard.recs("journal_id").await?.is_empty() || currency.is_empty() || !payment_date.is_truthy() {
                let early_payment_discount_mode = wizard.get("early_payment_discount_mode").await?;
                wizard.set("early_payment_discount_mode", early_payment_discount_mode).await?;
            } else {
                let batches = get_batches(&wizard).await?;
                let total_amount_values = total_amounts_to_pay(&wizard, &batches).await?;
                let amount = wizard
                    .get("amount")
                    .await?
                    .to_f64()
                    .ok_or_else(|| OdooError::internal("the wizard amount is not a float"))?;
                let early_payment_discount_mode = total_amount_values.epd_applied
                    && (currency_compare_amounts(&currency, amount, total_amount_values.amount_by_default).await?
                        == 0.0
                        || currency_compare_amounts(&currency, amount, total_amount_values.full_amount).await? == 0.0);
                wizard.set("early_payment_discount_mode", Value::from(early_payment_discount_mode)).await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_payment_difference(self)` (account_payment_register.py:871).
    pub async fn _compute_payment_difference(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            if wizard.get("payment_date").await?.is_truthy() {
                let batches = get_batches(&wizard).await?;
                let total_amount_values = total_amounts_to_pay(&wizard, &batches).await?;
                let amount = wizard
                    .get("amount")
                    .await?
                    .to_f64()
                    .ok_or_else(|| OdooError::internal("the wizard amount is not a float"))?;
                let installments_mode = wizard.get("installments_mode").await?;
                let payment_difference = if installments_mode == v!("overdue")
                    || installments_mode == v!("next")
                    || installments_mode == v!("before_date")
                {
                    total_amount_values.amount_for_difference - amount
                } else if installments_mode == v!("full") {
                    total_amount_values.full_amount_for_difference - amount
                } else {
                    total_amount_values.amount_for_difference - amount
                };
                wizard.set("payment_difference", Value::from(payment_difference)).await?;
            } else {
                wizard.set("payment_difference", v!(0.0)).await?;
            }
        }
        Ok(Ret::None)
    }
}
