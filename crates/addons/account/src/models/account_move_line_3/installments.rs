//! The installments data of `account.move.line`
//! (`odoo/addons/account/models/account_move_line.py` lines 3729-3790): the
//! per-term-line installment view of a move used by the payment widget.

use odoo::prelude::*;
use odoo_orm::fields_temporal::date_context_today;
use odoo_orm::method::{Params, Ret};
use odoo_orm::method;

use super::helpers::{call_value, ids_value, val_f64};

method! {
    /// `_get_installments_data(payment_currency=None, payment_date=None,
    /// next_payment_date=None)` (account_move_line.py:3729): the installment
    /// data of the payment-term lines of `self.move_id`. The `'line'` entry of
    /// each installment carries the ids of the term line (a recordset cannot
    /// travel in a dict value, contract §14).
    pub async fn _get_installments_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let payment_currency: Option<Value> = p.opt("payment_currency")?;
        let payment_date_arg: Option<Value> = p.opt("payment_date")?;
        let next_payment_date: Option<Value> = p.opt("next_payment_date")?;
        p.done()?;
        let related_move = recs.recs("move_id").await?;
        related_move.ensure_one()?;

        // payment_date = payment_date or fields.Date.context_today(self)
        let payment_date = match payment_date_arg {
            Some(date) if date.is_truthy() => date,
            _ => Value::from(date_context_today(recs, None).await?),
        };

        // term_lines = self.sorted(key=lambda line: (line.date_maturity or date.max, line.date))
        let term_lines = recs
            .sorted_by(
                |line| {
                    Box::pin(async move {
                        let date_maturity = line.get("date_maturity").await?;
                        let date = line.get("date").await?;
                        Ok(Value::Tuple(vec![
                            if date_maturity.is_truthy() {
                                date_maturity
                            } else {
                                Value::from(chrono::NaiveDate::MAX)
                            },
                            date,
                        ]))
                    })
                },
                false,
            )
            .await?;
        let sign = val_f64(&related_move.get("direction_sign").await?, "move.direction_sign")?;
        let mut installments: Vec<Value> = Vec::new();
        // Python: `first_installment_mode = False` / `current_installment_mode = False`
        let mut first_installment_mode: Option<&str> = None;
        let mut current_installment_mode: Option<&str> = None;
        for (index, line) in term_lines.iter().enumerate() {
            let number = (index + 1) as i64;
            let date_maturity = line.get("date_maturity").await?;
            let date = line.get("date").await?;
            let amount_residual_currency =
                val_f64(&line.get("amount_residual_currency").await?, "line.amount_residual_currency")?;
            let amount_residual = val_f64(&line.get("amount_residual").await?, "line.amount_residual")?;
            let installment = Value::Object(vals! {
                "number": number,
                "line": ids_value(&line),
                "date_maturity": if date_maturity.is_truthy() { date_maturity.clone() } else { date.clone() },
                "amount_residual_currency": Value::from(amount_residual_currency),
                "amount_residual": Value::from(amount_residual),
                "amount_residual_currency_unsigned": Value::from(-sign * amount_residual_currency),
                "amount_residual_unsigned": Value::from(-sign * amount_residual),
                "type": "other",
                "reconciled": line.get("reconciled").await?,
            });
            installments.push(installment);

            // Already reconciled.
            if line.get("reconciled").await?.is_truthy() {
                continue;
            }

            // Early payment discount.
            // In that case, we want to report the difference of the epd and display it on the UI.
            let line_currency = line.recs("currency_id").await?;
            // `payment_currency or line.currency_id`
            let discount_currency = match &payment_currency {
                Some(currency) if currency.is_truthy() => currency.clone(),
                _ => ids_value(&line_currency),
            };
            let is_eligible = call_value(
                related_move
                    .call(
                        "_is_eligible_for_early_payment_discount",
                        &[discount_currency, payment_date.clone()],
                        &Object::new(),
                    )
                    .await?,
                "move._is_eligible_for_early_payment_discount",
            )?
            .is_truthy();
            if is_eligible {
                let discount_amount_currency =
                    val_f64(&line.get("discount_amount_currency").await?, "line.discount_amount_currency")?;
                let discount_balance = val_f64(&line.get("discount_balance").await?, "line.discount_balance")?;
                let amount_currency = val_f64(&line.get("amount_currency").await?, "line.amount_currency")?;
                let balance = val_f64(&line.get("balance").await?, "line.balance")?;
                let Some(Value::Object(installment)) = installments.last_mut() else {
                    unreachable!("the installment was just pushed");
                };
                for (key, value) in vals! {
                    "amount_residual_currency": Value::from(discount_amount_currency),
                    "amount_residual": Value::from(discount_balance),
                    "amount_residual_currency_unsigned": Value::from(-sign * discount_amount_currency),
                    "amount_residual_unsigned": Value::from(-sign * discount_balance),
                    "discount_amount_currency": Value::from(amount_currency - discount_amount_currency),
                    "discount_amount": Value::from(balance - discount_balance),
                    "type": "early_payment_discount",
                } {
                    installment.insert(key, value);
                }
                continue;
            }

            // Installments.
            // In case of overdue, all of them are sum as a default amount to be paid.
            // The next installment is added for the difference.
            if line.get("display_type").await? == v!("payment_term") {
                let maturity_or_date =
                    if date_maturity.is_truthy() { date_maturity.clone() } else { date.clone() };
                if next_payment_date.as_ref().map_or(false, Value::is_truthy)
                    && maturity_or_date.py_cmp(next_payment_date.as_ref().unwrap())
                        != Some(std::cmp::Ordering::Greater)
                {
                    current_installment_mode = Some("before_date");
                } else if maturity_or_date.py_cmp(&payment_date) == Some(std::cmp::Ordering::Less) {
                    // Collect all overdue installments.
                    first_installment_mode = Some("overdue");
                    current_installment_mode = Some("overdue");
                } else if first_installment_mode.is_none() {
                    // Suggest the next installment in case of no overdue.
                    first_installment_mode = Some("next");
                    current_installment_mode = Some("next");
                } else if current_installment_mode == Some("overdue") {
                    // After an overdue, just add the next installment for the difference.
                    current_installment_mode = Some("next");
                }
                // installment['type'] = current_installment_mode — `False` when
                // no mode is set yet
                let Some(Value::Object(installment)) = installments.last_mut() else {
                    unreachable!("the installment was just pushed");
                };
                installment.insert(
                    "type".to_string(),
                    current_installment_mode.map(|mode| v!(mode)).unwrap_or(Value::Bool(false)),
                );
            }
        }
        Ok(Ret::Value(Value::from_vec(installments)))
    }
}
