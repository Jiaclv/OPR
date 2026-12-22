//! The payment-widget and display computes of `AccountMove`
//! (`odoo/addons/account/models/account_move.py` lines 1501-1581): the
//! reversal counter, the outstanding credits/debits widget, the
//! has-outstanding flag and the preferred payment method line.

use odoo::prelude::*;
use odoo_orm::fields_temporal::date_to_string;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::compute_sequence::is_sale_document;
use super::helpers::{call_value, rec_ids_value};

method! {
    /// `_compute_reversal_move_count(self)` (account_move.py:1502),
    /// `@api.depends('reversal_move_ids')`.
    pub async fn _compute_reversal_move_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for mv in recs.iter() {
            let count = mv.recs("reversal_move_ids").await?.len();
            mv.set("reversal_move_count", Value::Int(count as i64)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_payments_widget_to_reconcile_info(self)` (account_move.py:1507),
    /// `@api.depends('commercial_partner_id')`.
    pub async fn _compute_payments_widget_to_reconcile_info(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for mv in recs.iter() {
            mv.set("invoice_outstanding_credits_debits_widget", Value::Bool(false)).await?;

            let state = mv.get("state").await?.to_string();
            let payment_state = mv.get("payment_state").await?.to_string();
            let is_invoice = call_value(
                mv.call("is_invoice", &[v!(true)], &Object::new()).await?,
            );
            // `not move._origin`: unsaved record: no move id to reconcile with
            if !["draft", "posted"].contains(&state.as_str())
                || !["not_paid", "partial"].contains(&payment_state.as_str())
                || !is_invoice.is_truthy()
                || mv.origin().is_empty()
            {
                continue;
            }

            let pay_term_lines = mv
                .recs("line_ids")
                .await?
                .filtered(|line| {
                    Box::pin(async move {
                        let account_type = line.recs("account_id").await?.get("account_type").await?;
                        Ok(account_type == v!("asset_receivable") || account_type == v!("liability_payable"))
                    })
                })
                .await?;

            let company = mv.recs("company_id").await?;
            let company_ids = rec_ids_value(&company)?;
            // `move._check_company_domain(move.company_id)` (a BaseModel method)
            let company_domain = match mv
                .call("_check_company_domain", &[company_ids.clone()], &Object::new())
                .await?
            {
                Ret::Value(domain) => domain.as_slice().map(<[Value]>::to_vec).unwrap_or_default(),
                _ => Vec::new(),
            };
            let is_inbound = call_value(mv.call("is_inbound", &[], &Object::new()).await?);
            let commercial_partner_id = mv.recs("commercial_partner_id").await?.get("id").await?;
            let mut domain = vec![
                v!(["account_id", "in", rec_ids_value(&pay_term_lines.recs("account_id").await?)?]),
                v!(["parent_state", "=", "posted"]),
            ];
            // `'|', *move._check_company_domain(move.company_id),
            //  ('company_id', 'child_of', move.company_id.id)`
            domain.push(v!("|"));
            domain.extend(company_domain);
            domain.push(v!(["company_id", "child_of", company_ids.clone()]));
            domain.push(v!(["partner_id", "=", commercial_partner_id]));
            domain.push(v!(["reconciled", "=", false]));
            domain.push(v!(["balance", if is_inbound.is_truthy() { "<" } else { ">" }, 0.0]));
            domain.push(v!("|"));
            domain.push(v!(["amount_residual", "!=", 0.0]));
            domain.push(v!(["amount_residual_currency", "!=", 0.0]));

            let mut payments_widget_vals = v!({
                "outstanding": true,
                "content": Value::array(),
                "move_id": mv.origin().id()?.to_value(),
                "title": if is_inbound.is_truthy() { "Outstanding credits" } else { "Outstanding debits" },
            });
            let move_currency = mv.recs("currency_id").await?;

            for line in recs
                .model("account.move.line")
                .search(&Value::from_vec(domain), 0, None, None)
                .await?
                .iter()
            {
                let line_currency = line.recs("currency_id").await?;
                // `if line.currency_id == move.currency_id:` — recordset equality
                let amount = if line_currency == move_currency {
                    // Same foreign currency.
                    line.get("amount_residual_currency").await?.to_f64().unwrap_or(0.0).abs()
                } else {
                    // Different foreign currencies.
                    // `line.company_currency_id._convert(abs(line.amount_residual),
                    //      move.currency_id, move.company_id, line.date)`
                    let from_amount = line.get("amount_residual").await?.to_f64().unwrap_or(0.0).abs();
                    let company_currency = line.recs("company_currency_id").await?;
                    call_value(
                        company_currency
                            .call(
                                "_convert",
                                &[
                                    Value::from(from_amount),
                                    rec_ids_value(&move_currency)?,
                                    company_ids.clone(),
                                    line.get("date").await?,
                                ],
                                &Object::new(),
                            )
                            .await?,
                    )
                    .to_f64()
                    .unwrap_or(0.0)
                };

                let is_zero = call_value(
                    move_currency.call("is_zero", &[Value::from(amount)], &Object::new()).await?,
                );
                if is_zero.is_truthy() {
                    continue;
                }

                if let Some(widget) = payments_widget_vals.as_object_mut() {
                    if let Some(content) = widget.get_mut("content").and_then(Value::as_array_mut) {
                        content.push(v!({
                            "move_name": line.recs("move_id").await?.get("name").await?,
                            "amount": amount,
                            "currency_id": move_currency.get("id").await?,
                            "id": line.id()?.to_value(),
                            "move_id": line.recs("move_id").await?.get("id").await?,
                            "date": date_to_string(&line.get("date").await?)?,
                            "account_payment_id": line.recs("payment_id").await?.get("id").await?,
                            "ref": if line.get("ref").await?.is_truthy() {
                                line.get("ref").await?
                            } else {
                                v!("")
                            },
                        }));
                    }
                }
            }

            // `if payments_widget_vals['content']:`
            let has_content = payments_widget_vals
                .get("content")
                .and_then(Value::as_slice)
                .map(|items| !items.is_empty())
                .unwrap_or(false);
            if has_content {
                mv.set("invoice_outstanding_credits_debits_widget", payments_widget_vals).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_invoice_has_outstanding(self)` (account_move.py:1570),
    /// `@api.depends('invoice_outstanding_credits_debits_widget')`.
    pub async fn _compute_invoice_has_outstanding(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for mv in recs.iter() {
            let widget = mv.get("invoice_outstanding_credits_debits_widget").await?;
            mv.set("invoice_has_outstanding", Value::Bool(widget.is_truthy())).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_preferred_payment_method_line_id(self)` (account_move.py:1575),
    /// `@api.depends('partner_id', 'company_id')`.
    pub async fn _compute_preferred_payment_method_line_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for mv in recs.iter() {
            let company = mv.recs("company_id").await?;
            let partner = mv.recs("partner_id").await?.with_company(&company).await?;
            if is_sale_document(&mv, false).await? {
                let payment_method_line = partner.recs("property_inbound_payment_method_line_id").await?;
                mv.set("preferred_payment_method_line_id", rec_ids_value(&payment_method_line)?).await?;
            } else {
                let payment_method_line = partner.recs("property_outbound_payment_method_line_id").await?;
                mv.set("preferred_payment_method_line_id", rec_ids_value(&payment_method_line)?).await?;
            }
        }
        Ok(Ret::None)
    }
}
