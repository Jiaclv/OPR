//! The `invoice_payments_widget` computes of `AccountMove`
//! (`odoo/addons/account/models/account_move.py` lines 1583-1676): the
//! reconciled-payment entries the invoice form shows.
//!
//! The `partial_info` dicts come from `_get_all_reconciled_invoice_partials`
//! (account_move.py:5587, unit account-mdl-account_move_6). A recordset cannot
//! travel through a dynamic call (contract §14): the port's `aml` and
//! `currency` keys carry the ids of the records, which this module browses
//! back (see the status file).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::helpers::{call_value, format_lang_env, ids_of_value, is_invoice};

method! {
    /// `_prepare_payments_widget_reconciled_info(self, partial_info)`
    /// (account_move.py:1583): build an entry in
    /// `invoice_payments_widget['content']`.
    ///
    /// :param partial_info: One of the elements returned by
    ///                      '_get_all_reconciled_invoice_partials'.
    /// :return:             A dictionary.
    pub async fn _prepare_payments_widget_reconciled_info(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let partial_info = p.get("partial_info", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        let Value::Object(partial_info) = &partial_info else {
            return Err(OdooError::internal("partial_info must be a dict"));
        };
        // `counterpart_line = partial_info['aml']` — the ids of the counterpart
        // line (see the module docstring)
        let aml_ids = partial_info
            .get("aml")
            .ok_or_else(|| OdooError::internal("KeyError: 'aml'"))?;
        let counterpart_line = recs.model("account.move.line").browse(ids_of_value(aml_ids));
        let mv = counterpart_line.recs("move_id").await?;

        // `if counterpart_line.move_id.ref: '%s (%s)' % (name, ref) else name`
        let move_name = mv.get("name").await?.to_string();
        let move_ref = mv.get("ref").await?;
        let reconciliation_ref = if move_ref.is_truthy() {
            format!("{move_name} ({})", move_ref.to_string())
        } else {
            move_name
        };
        // `if counterpart_line.amount_currency and
        //  counterpart_line.currency_id != counterpart_line.company_id.currency_id`
        let amount_currency = counterpart_line.get("amount_currency").await?;
        let line_currency = counterpart_line.recs("currency_id").await?;
        let company_currency = counterpart_line.recs("company_id").await?.recs("currency_id").await?;
        let foreign_currency = if amount_currency.is_truthy() && line_currency != company_currency {
            Some(line_currency)
        } else {
            None
        };

        let balance = counterpart_line.get("balance").await?.to_f64().unwrap_or(0.0);
        let amount_company_currency = format_lang_env(recs, balance.abs(), Some(&company_currency)).await?;
        let amount_foreign_currency = match &foreign_currency {
            Some(currency) => {
                let amount = amount_currency.to_f64().unwrap_or(0.0);
                Value::from(format_lang_env(recs, amount.abs(), Some(currency)).await?)
            }
            None => Value::Null,
        };
        // `self.env.user.has_group('account.group_account_readonly')`
        let has_group = call_value(
            recs.env()
                .user()
                .call("has_group", &[v!("account.group_account_readonly")], &Object::new())
                .await?,
        )
        .is_truthy();
        let can_open_move = has_group
            || mv.get("origin_payment_id").await?.is_truthy()
            || is_invoice(&mv, true).await?;

        // `counterpart_line.journal_id.company_id.name if
        //  counterpart_line.journal_id.company_id != self.company_id else False`
        let journal = counterpart_line.recs("journal_id").await?;
        let journal_company = journal.recs("company_id").await?;
        let company_name = if journal_company != recs.recs("company_id").await? {
            journal_company.get("name").await?
        } else {
            Value::Bool(false)
        };

        let mut entry = Object::new();
        entry.insert("name".to_string(), counterpart_line.get("name").await?);
        entry.insert("journal_name".to_string(), journal.get("name").await?);
        entry.insert("company_name".to_string(), company_name);
        entry.insert(
            "amount".to_string(),
            partial_info
                .get("amount")
                .cloned()
                .ok_or_else(|| OdooError::internal("KeyError: 'amount'"))?,
        );
        // `partial_info['currency'].id` — the currency travels as its id
        entry.insert(
            "currency_id".to_string(),
            partial_info
                .get("currency")
                .cloned()
                .ok_or_else(|| OdooError::internal("KeyError: 'currency'"))?,
        );
        entry.insert("date".to_string(), counterpart_line.get("date").await?);
        entry.insert(
            "partial_id".to_string(),
            partial_info
                .get("partial_id")
                .cloned()
                .ok_or_else(|| OdooError::internal("KeyError: 'partial_id'"))?,
        );
        entry.insert("account_payment_id".to_string(), counterpart_line.get("payment_id").await?);
        entry.insert(
            "payment_method_name".to_string(),
            counterpart_line
                .recs("payment_id")
                .await?
                .recs("payment_method_line_id")
                .await?
                .get("name")
                .await?,
        );
        entry.insert("move_id".to_string(), mv.id()?.to_value());
        // `counterpart_line.move_id.move_type in {'in_refund', 'out_refund'}`
        let move_type = mv.get("move_type").await?.to_string();
        entry.insert(
            "is_refund".to_string(),
            Value::from(move_type == "in_refund" || move_type == "out_refund"),
        );
        entry.insert("ref".to_string(), Value::from(reconciliation_ref));
        // these are necessary for the views to change depending on the values
        entry.insert(
            "is_exchange".to_string(),
            partial_info
                .get("is_exchange")
                .cloned()
                .ok_or_else(|| OdooError::internal("KeyError: 'is_exchange'"))?,
        );
        // the invoicing users only manage the invoices and the payments, the other entries are part of the accounting
        entry.insert("can_open_move".to_string(), Value::from(can_open_move));
        entry.insert("amount_company_currency".to_string(), Value::from(amount_company_currency));
        entry.insert("amount_foreign_currency".to_string(), amount_foreign_currency);
        Ok(Ret::Value(Value::Object(entry)))
    }
}

method! {
    /// `_compute_payments_widget_reconciled_info(self)` (account_move.py:1633),
    /// `@api.depends('move_type', 'line_ids.amount_residual')`
    /// `@api.depends_context('uid')`.
    pub async fn _compute_payments_widget_reconciled_info(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for mv in recs.iter() {
            // `payments_widget_vals = {'title': ..., 'outstanding': False,
            //  'content': [], 'exchange_info': {...}}` — the port builds the
            // content list and the exchange info separately, then assembles
            // the dict (Python dict insertion order kept).
            let mut content: Vec<Value> = Vec::new();
            let mut exchange_line_ids: Vec<Value> = Vec::new();
            let mut exchange_amount = 0.0;
            let mut exchange_info_box: Option<Object> = None;

            let state = mv.get("state").await?.to_string();
            if (state == "draft" || state == "posted") && is_invoice(&mv, true).await? {
                let partial_info_list = call_value(
                    mv.sudo(true)
                        .call("_get_all_reconciled_invoice_partials", &[], &Object::new())
                        .await?,
                );
                for partial_info in partial_info_list.as_slice().unwrap_or(&[]).iter() {
                    let Value::Object(partial_info) = partial_info else {
                        return Err(OdooError::internal(
                            "_get_all_reconciled_invoice_partials() must return dicts",
                        ));
                    };
                    if partial_info
                        .get("is_exchange")
                        .map(Value::is_truthy)
                        .ok_or_else(|| OdooError::internal("KeyError: 'is_exchange'"))?
                    {
                        let aml_ids = partial_info
                            .get("aml")
                            .ok_or_else(|| OdooError::internal("KeyError: 'aml'"))?;
                        let counterpart_line =
                            mv.model("account.move.line").browse(ids_of_value(aml_ids));
                        exchange_line_ids.push(counterpart_line.id()?.to_value());
                        exchange_amount += counterpart_line.get("balance").await?.to_f64().unwrap_or(0.0);
                        continue;
                    }
                    let entry = mv
                        .call(
                            "_prepare_payments_widget_reconciled_info",
                            &[Value::Object(partial_info.clone())],
                            &Object::new(),
                        )
                        .await?;
                    content.push(call_value(entry));
                }

                // `move.company_currency_id.compare_amounts(exchange_amount, 0)`
                let company_currency = mv.recs("company_currency_id").await?;
                let comparison = call_value(
                    company_currency
                        .call("compare_amounts", &[Value::from(exchange_amount), v!(0)], &Object::new())
                        .await?,
                )
                .to_f64()
                .unwrap_or(0.0);
                let exchange_label = if comparison == 0.0 {
                    if !exchange_line_ids.is_empty() {
                        Value::from("See exchange information")
                    } else {
                        Value::from("")
                    }
                } else if comparison > 0.0 {
                    Value::from("Exchange Profit")
                } else {
                    Value::from("Exchange Loss")
                };
                let amount_formatted = format_lang_env(
                    &mv,
                    exchange_amount.abs(),
                    Some(&company_currency),
                )
                .await?;
                let mut exchange_info = Object::new();
                exchange_info.insert("line_ids".to_string(), Value::from_vec(exchange_line_ids));
                exchange_info.insert("exchange_amount".to_string(), Value::from(exchange_amount));
                exchange_info.insert("label".to_string(), exchange_label);
                exchange_info.insert(
                    "exchange_amount_formatted".to_string(),
                    Value::from(amount_formatted),
                );
                exchange_info_box = Some(exchange_info);
            }

            // `if payments_widget_vals['content']: ... sorted(...)` else False
            if !content.is_empty() {
                content.sort_by(|a, b| {
                    let a_date =
                        a.as_object().and_then(|entry| entry.get("date")).cloned().unwrap_or(Value::Null);
                    let b_date =
                        b.as_object().and_then(|entry| entry.get("date")).cloned().unwrap_or(Value::Null);
                    a_date.py_cmp(&b_date).unwrap_or(std::cmp::Ordering::Equal)
                });
                let mut payments_widget_vals = Object::new();
                payments_widget_vals.insert("title".to_string(), v!("Less Payment"));
                payments_widget_vals.insert("outstanding".to_string(), Value::Bool(false));
                payments_widget_vals.insert("content".to_string(), Value::Array(content));
                payments_widget_vals.insert(
                    "exchange_info".to_string(),
                    Value::Object(exchange_info_box.unwrap_or_default()),
                );
                mv.set("invoice_payments_widget", Value::Object(payments_widget_vals)).await?;
            } else {
                mv.set("invoice_payments_widget", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}
