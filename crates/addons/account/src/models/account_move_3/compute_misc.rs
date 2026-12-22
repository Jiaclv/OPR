//! The remaining computes of `AccountMove`
//! (`odoo/addons/account/models/account_move.py` lines 2346-2712): the QR-code
//! and amount-in-words displays, the incoterm, the abnormal-invoice warnings,
//! the alerts, the reconciled payments, the document tax mode and the cash
//! rounding, plus the two `_search_*` methods of this range.

use std::collections::HashMap;

use odoo::prelude::*;
use odoo_orm::fields_selection::selection_description_selection;
use odoo_orm::fields_temporal::date_context_today;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_tools::misc::OrderedSet;
use odoo_tools::sql::{SQL, SqlArg};

use super::helpers::{
    call_value, format_date_env, ids_of_value, ids_value, is_invoice, is_purchase_document,
    is_sale_document,
};

method! {
    /// `_compute_display_qr_code(self)` (account_move.py:2347),
    /// `@api.depends('company_id')`.
    pub async fn _compute_display_qr_code(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for mv in recs.iter() {
            let move_type = mv.get("move_type").await?.to_string();
            let qr_code = mv.recs("company_id").await?.get("qr_code").await?.is_truthy();
            let display = (move_type == "out_invoice"
                || move_type == "out_receipt"
                || move_type == "in_invoice"
                || move_type == "in_receipt")
                && qr_code;
            mv.set("display_qr_code", Value::from(display)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_display_link_qr_code(self)` (account_move.py:2355),
    /// `@api.depends('company_id')`.
    pub async fn _compute_display_link_qr_code(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for mv in recs.iter() {
            let move_type = mv.get("move_type").await?.to_string();
            let link_qr_code = mv.recs("company_id").await?.get("link_qr_code").await?.is_truthy();
            let display = (move_type == "out_invoice"
                || move_type == "out_receipt"
                || move_type == "in_invoice"
                || move_type == "in_receipt")
                && link_qr_code;
            mv.set("display_link_qr_code", Value::from(display)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_amount_total_words(self)` (account_move.py:2363),
    /// `@api.depends('amount_total', 'currency_id')`.
    pub async fn _compute_amount_total_words(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for mv in recs.iter() {
            let amount_total = mv.get("amount_total").await?;
            let currency = mv.recs("currency_id").await?;
            let words = call_value(
                currency.call("amount_to_text", &[amount_total], &Object::new()).await?,
            )
            .to_string();
            mv.set("amount_total_words", Value::from(words.replace(',', ""))).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_incoterm(self)` (account_move.py:2368),
    /// `@api.depends('company_id', 'move_type')`.
    pub async fn _compute_incoterm(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for mv in recs.iter() {
            let move_type = mv.get("move_type").await?.to_string();
            if move_type.starts_with("out_") {
                let incoterm_id = ids_value(&mv.recs("company_id").await?.recs("incoterm_id").await?);
                mv.set("invoice_incoterm_id", incoterm_id).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_linked_attachment_id(self, attachment_field, binary_field)`
    /// (account_move.py:2373): helper to retreive Attachment from Binary
    /// fields. This is needed because fields.Many2one('ir.attachment') makes
    /// all attachments available to the user.
    pub async fn _compute_linked_attachment_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let attachment_field = required_name(&mut p, "attachment_field")?;
        let binary_field = required_name(&mut p, "binary_field")?;
        p.done()?;
        // `self.ids` — the stored ids (a record under construction contributes
        // its origin id, like Python's `OriginIds`)
        let ids: Vec<i64> = recs.origin_ids().iter().filter_map(Id::as_i64).collect();
        let attachments = recs
            .model("ir.attachment")
            .search(
                &v!([
                    v!(["res_model", "=", recs.model_name()]),
                    v!(["res_id", "in", ids]),
                    v!(["res_field", "=", binary_field]),
                ]),
                0,
                None,
                None,
            )
            .await?;
        // `move_vals = {att.res_id: att for att in attachments}` — the port
        // keeps the attachment ids, keyed by the stringified res_id
        let mut move_vals: Object = Object::new();
        for attachment in attachments.iter() {
            let res_id = attachment.get("res_id").await?.as_i64().unwrap_or(0);
            move_vals.insert(res_id.to_string(), ids_value(&attachment));
        }
        for mv in recs.iter() {
            // `move[attachment_field] = move_vals.get(move._origin.id, False)`
            let attachment = match super::helpers::origin_db_id(&mv) {
                Some(origin_id) => move_vals
                    .get(&origin_id.to_string())
                    .cloned()
                    .unwrap_or(Value::Bool(false)),
                None => Value::Bool(false),
            };
            mv.set(&attachment_field, attachment).await?;
        }
        Ok(Ret::None)
    }
}

/// A required string argument of a method (Python raises `TypeError` on a
/// missing positional argument; the port an internal error).
fn required_name(p: &mut Params, name: &str) -> OdooResult<String> {
    let value = p.get(name, Value::Null)?;
    value.as_str().map(str::to_string).ok_or_else(|| {
        OdooError::internal(format!("_compute_linked_attachment_id() missing argument: '{name}'"))
    })
}

method! {
    /// `_compute_incoterm_location(self)` (account_move.py:2387).
    pub async fn _compute_incoterm_location(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_invoice_incoterm_placeholder(self)` (account_move.py:2391),
    /// `@api.depends('company_id.incoterm_id')`.
    pub async fn _compute_invoice_incoterm_placeholder(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for mv in recs.iter() {
            let incoterm = mv.recs("company_id").await?.recs("incoterm_id").await?;
            let placeholder = if !incoterm.is_empty() {
                incoterm.get("display_name").await?
            } else {
                Value::from("Define a default in the settings")
            };
            mv.set("invoice_incoterm_placeholder", placeholder).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_abnormal_warnings(self)` (account_move.py:2396),
    /// `@api.depends('partner_id', 'invoice_date', 'amount_total')`: assign
    /// warning fields based on historical data.
    ///
    /// The last invoices (between 10 and 30) are used to compute the normal
    /// distribution. If the amount or days between invoices of the current
    /// invoice falls outside of the boundaries of the Bell curve, we warn the
    /// user.
    pub async fn _compute_abnormal_warnings(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let draft_invoices = if recs.env().context().get("disable_abnormal_invoice_detection").map(Value::is_truthy).unwrap_or(false)
        {
            recs.browse(())
        } else {
            recs.filtered(|mv| {
                Box::pin(async move {
                    let has_id = !mv.is_empty() && mv.id()?.is_truthy();
                    let state = mv.get("state").await?.to_string();
                    let amount_total = mv.get("amount_total").await?.is_truthy();
                    let partner = mv.recs("partner_id").await?;
                    let ignore_date = partner.get("ignore_abnormal_invoice_date").await?.is_truthy();
                    let ignore_amount = partner.get("ignore_abnormal_invoice_amount").await?.is_truthy();
                    Ok(has_id
                        && super::helpers::is_purchase_document(&mv, false).await?
                        && state == "draft"
                        && amount_total
                        && !(ignore_date && ignore_amount))
                })
            })
            .await?
        };
        let other_moves = recs.difference(&draft_invoices)?;
        other_moves.set("abnormal_amount_warning", Value::Bool(false)).await?;
        other_moves.set("abnormal_date_warning", Value::Bool(false)).await?;
        if draft_invoices.is_empty() {
            return Ok(Ret::None);
        }
        draft_invoices
            .flush_recordset(Some(&["invoice_date", "date", "amount_total", "partner_id", "move_type", "company_id"]))
            .await?;
        let today = date_context_today(recs, None).await?;
        let cr = recs.env().cr();
        cr.execute_named(
            r#"
            WITH previous_invoices AS (
                  SELECT this.id,
                         other.invoice_date,
                         other.amount_total,
                         LAG(other.invoice_date) OVER invoice - other.invoice_date AS date_diff
                    FROM account_move this
                    JOIN account_move other USING (partner_id, move_type, company_id, currency_id)
                   WHERE other.state = 'posted'
                     AND other.invoice_date <= COALESCE(this.invoice_date, this.date, %(today)s)
                     AND this.id = ANY(%(move_ids)s)
                     AND this.id != other.id
                  WINDOW invoice AS (PARTITION BY this.id ORDER BY other.invoice_date DESC)
            ), stats AS (
                  SELECT id,
                         MAX(invoice_date)          OVER invoice AS last_invoice_date,
                         AVG(date_diff)             OVER invoice AS date_diff_mean,
                         STDDEV_SAMP(date_diff)     OVER invoice AS date_diff_deviation,
                         AVG(amount_total)          OVER invoice AS amount_mean,
                         STDDEV_SAMP(amount_total)  OVER invoice AS amount_deviation,
                         ROW_NUMBER()               OVER invoice AS row_number
                    FROM previous_invoices
                  WINDOW invoice AS (PARTITION BY id ORDER BY invoice_date DESC)
            )
              SELECT id, last_invoice_date, date_diff_mean, date_diff_deviation, amount_mean, amount_deviation
                FROM stats
               WHERE row_number BETWEEN 10 AND 30
            ORDER BY row_number ASC
            "#,
            &vals! {
                "today": Value::from(today),
                "move_ids": Value::from_vec(draft_invoices.int_ids()?),
            },
        )
        .await?;
        // `result = {invoice: vals for invoice, *vals in self.env.cr.fetchall()}`
        let mut result: HashMap<i64, Vec<Value>> = HashMap::new();
        for row in cr.fetchall().await? {
            if let Some(id) = row.first().and_then(Value::as_i64) {
                result.insert(id, row[1..].to_vec());
            }
        }
        for mv in draft_invoices.iter() {
            let invoice_date = match mv.get("invoice_date").await? {
                date if date.is_truthy() => date.as_date().ok_or_else(|| {
                    OdooError::internal("move.invoice_date must be a date")
                })?,
                _ => today,
            };
            // `result.get(move._origin.id, (invoice_date, 0, 1e10, 0, 1e10))`
            let (last_invoice_date, date_diff_mean, date_diff_deviation, amount_mean, amount_deviation) =
                match super::helpers::origin_db_id(&mv).and_then(|id| result.get(&id)) {
                    Some(vals) if vals.len() >= 5 => {
                        let last_invoice_date = vals[0].as_date().ok_or_else(|| {
                            OdooError::internal("stats.last_invoice_date must be a date")
                        })?;
                        (
                            last_invoice_date,
                            vals[1].to_f64().unwrap_or(0.0),
                            vals[2].to_f64().unwrap_or(0.0),
                            vals[3].to_f64().unwrap_or(0.0),
                            vals[4].to_f64().unwrap_or(0.0),
                        )
                    }
                    _ => (invoice_date, 0.0, 10000000000.0, 0.0, 10000000000.0),
                };

            let mut date_diff_deviation = date_diff_deviation;
            if date_diff_mean > 25.0 {
                // Correct for varying days per month and leap years
                // If we have a recurring invoice every month, the mean will be ~30.5 days, and the deviation ~1 day.
                // We need to add some wiggle room for the month of February otherwise it will trigger because 28 days is outside of the range
                date_diff_deviation += 1.0;
            }

            let wiggle_room_date = 2.0 * date_diff_deviation;
            let partner = mv.recs("partner_id").await?;
            let ignore_date = partner.get("ignore_abnormal_invoice_date").await?.is_truthy();
            let days_since_last = (invoice_date - last_invoice_date).num_days();
            let warning_date = !ignore_date
                && days_since_last < (date_diff_mean - wiggle_room_date) as i64;
            let abnormal_date_warning = if warning_date {
                // `fields.Date.add(last_invoice_date, days=int(...))`
                let expected_date =
                    last_invoice_date + chrono::Duration::days((date_diff_mean - wiggle_room_date) as i64);
                let partner_name = partner.get("display_name").await?.to_string();
                let mean = (date_diff_mean as i64).to_string();
                let wiggle = (wiggle_room_date as i64).to_string();
                Value::from(format!(
                    "The billing frequency for {partner_name} appears unusual. Based on your historical data, \
                     the expected next invoice date is not before {} (every {mean} (\u{b1} {wiggle}) days).\n\
                     Please verify if this date is accurate.",
                    format_date_env(recs, &Value::from(expected_date)).await?,
                ))
            } else {
                Value::Bool(false)
            };
            mv.set("abnormal_date_warning", abnormal_date_warning).await?;

            let wiggle_room_amount = 2.0 * amount_deviation;
            let amount_total = mv.get("amount_total").await?.to_f64().unwrap_or(0.0);
            let ignore_amount = partner.get("ignore_abnormal_invoice_amount").await?.is_truthy();
            let warning_amount = !ignore_amount
                && !(amount_mean - wiggle_room_amount <= amount_total
                    && amount_total <= amount_mean + wiggle_room_amount);
            let abnormal_amount_warning = if warning_amount {
                let partner_name = partner.get("display_name").await?.to_string();
                let currency = mv.recs("currency_id").await?;
                let mean = call_value(
                    currency.call("format", &[Value::from(amount_mean)], &Object::new()).await?,
                )
                .to_string();
                let wiggle = call_value(
                    currency
                        .call("format", &[Value::from(wiggle_room_amount)], &Object::new())
                        .await?,
                )
                .to_string();
                Value::from(format!(
                    "The amount for {partner_name} appears unusual. Based on your historical data, \
                     the expected amount is {mean} (\u{b1} {wiggle}).\nPlease verify if this amount is accurate."
                ))
            } else {
                Value::Bool(false)
            };
            mv.set("abnormal_amount_warning", abnormal_amount_warning).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_alerts(self)` (account_move.py:2503),
    /// `@api.depends('state', 'invoice_line_ids', ..., 'abnormal_date_warning')`.
    pub async fn _compute_alerts(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for mv in recs.iter() {
            let alerts = call_value(mv.call("_get_alerts", &[], &Object::new()).await?);
            mv.set("alerts", alerts).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_taxes_legal_notes(self)` (account_move.py:2509),
    /// `@api.depends('line_ids.tax_ids')` `@api.depends_context('lang')`.
    pub async fn _compute_taxes_legal_notes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for mv in recs.iter() {
            let taxes = mv.recs("line_ids").await?.recs("tax_ids").await?;
            let ordered = OrderedSet::new(taxes.iter());
            let mut notes = String::new();
            for tax in ordered.iter() {
                let legal_notes = tax.get("invoice_legal_notes").await?;
                if !odoo_tools::mail::is_html_empty(legal_notes.as_str()) {
                    notes.push_str(&legal_notes.to_string());
                }
            }
            mv.set("taxes_legal_notes", Value::from(notes)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_next_payment_date(self)` (account_move.py:2518),
    /// `@api.depends('line_ids.payment_date', 'line_ids.reconciled')`.
    pub async fn _compute_next_payment_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for mv in recs.iter() {
            let payment_dates = mv
                .recs("line_ids")
                .await?
                .filtered(|line| {
                    Box::pin(async move {
                        Ok(line.get("payment_date").await?.is_truthy()
                            && !line.get("reconciled").await?.is_truthy())
                    })
                })
                .await?
                .mapped("payment_date")
                .await?;
            // `min([line.payment_date ...], default=False)`
            let next = payment_dates
                .iter()
                .min_by(|a, b| a.py_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
                .cloned()
                .unwrap_or(Value::Bool(false));
            mv.set("next_payment_date", next).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_display_send_button(self)` (account_move.py:2523),
    /// `@api.depends('move_type', 'state')`.
    pub async fn _compute_display_send_button(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for mv in recs.iter() {
            let state = mv.get("state").await?.to_string();
            let display = is_sale_document(&mv, false).await? && state == "posted";
            mv.set("display_send_button", Value::from(display)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_highlight_send_button(self)` (account_move.py:2528),
    /// `@api.depends('is_being_sent', 'invoice_pdf_report_id')`.
    pub async fn _compute_highlight_send_button(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for mv in recs.iter() {
            let is_being_sent = mv.get("is_being_sent").await?.is_truthy();
            let invoice_pdf_report_id = mv.get("invoice_pdf_report_id").await?.is_truthy();
            mv
                .set(
                    "highlight_send_button",
                    Value::from(!is_being_sent && !invoice_pdf_report_id),
                )
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_reconciled_payment_ids(self)` (account_move.py:2533),
    /// `@api.depends('line_ids.matched_debit_ids', 'line_ids.matched_credit_ids',
    ///  'matched_payment_ids', 'matched_payment_ids.state')`: retrieve the
    /// payments reconciled to the invoices through the reconciliation
    /// (account.partial.reconcile).
    pub async fn _compute_reconciled_payment_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.model("account.payment").flush_model(Some(&["move_id"])).await?;
        recs.model("account.move.line").flush_model(Some(&["move_id", "account_id"])).await?;
        recs.model("account.partial.reconcile").flush_model(Some(&["debit_move_id", "credit_move_id"])).await?;
        recs.model("account.account").flush_model(Some(&["account_type"])).await?;

        // `dict(self.env.execute_query(...)) if self.ids else {}`
        let mut invoice_payment_links: HashMap<i64, Vec<i64>> = HashMap::new();
        let ids: Vec<i64> = recs.ids().iter().filter_map(Id::as_i64).collect();
        if !ids.is_empty() {
            let query = SQL::format(
                r#"
            SELECT
                invoice.id,
                ARRAY_AGG(DISTINCT payment.id) AS payment_ids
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
                AND invoice.id IN %s
                AND line.id != counterpart_line.id
            GROUP BY invoice.id
            "#,
                [SqlArg::Value(Value::from_vec(ids))],
            )?;
            for row in recs.env().execute_query(&query).await? {
                let invoice_id = row.first().and_then(Value::as_i64).unwrap_or(0);
                let payment_ids = row
                    .get(1)
                    .and_then(Value::as_slice)
                    .map(|ids| ids.iter().filter_map(Value::as_i64).collect())
                    .unwrap_or_default();
                invoice_payment_links.insert(invoice_id, payment_ids);
            }
        }
        for mv in recs.iter() {
            let link_ids = mv
                .id()?
                .as_i64()
                .and_then(|id| invoice_payment_links.get(&id))
                .cloned()
                .unwrap_or_default();
            let payments = mv
                .model("account.payment")
                .browse(link_ids)
                .union_one(&mv.sudo(true).recs("matched_payment_ids").await?)?;
            let filtered = payments.call("_filtered_access", &[v!("read")], &Object::new()).await?;
            let Ret::Records(filtered) = filtered else {
                return Err(OdooError::internal("_filtered_access() did not return a recordset"));
            };
            mv.sudo(true)
                .set("reconciled_payment_ids", ids_value(&filtered))
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_next_payment_date(self, operator, value)` (account_move.py:2569).
    pub async fn _search_next_payment_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator = p.get("operator", String::new())?;
        let value = p.get("value", Value::Null)?;
        p.done()?;
        if operator != "in" && operator != "<" && operator != "<=" {
            // Python: `return NotImplemented` — the ORM turns it into a
            // `TypeError` for the unsupported operator
            return Err(OdooError::internal(format!(
                "TypeError: unsupported operator {operator:?} for _search_next_payment_date"
            )));
        }
        // `[('line_ids', 'any', [('reconciled', '=', False), ('payment_date', operator, value)])]`
        let inner = Value::from_vec(vec![
            Value::from_vec(vec![Value::from("reconciled"), Value::from("="), Value::Bool(false)]),
            Value::from_vec(vec![Value::from("payment_date"), Value::from(operator), value]),
        ]);
        Ok(Ret::Value(Value::from_vec(vec![Value::from_vec(vec![
            Value::from("line_ids"),
            Value::from("any"),
            inner,
        ])])))
    }
}

method! {
    /// `_compute_no_followup(self)` (account_move.py:2575),
    /// `@api.depends('line_ids.no_followup')`.
    pub async fn _compute_no_followup(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for mv in recs.iter() {
            if is_invoice(&mv, false).await? {
                let lines = mv
                    .recs("line_ids")
                    .await?
                    .filtered(|line| {
                        Box::pin(async move {
                            let account_type = line.get("account_type").await?.to_string();
                            Ok(account_type == "asset_receivable" || account_type == "liability_payable")
                        })
                    })
                    .await?;
                // `lines[0].no_followup if lines else True`
                let no_followup = if lines.is_empty() {
                    Value::Bool(true)
                } else {
                    lines.at(0)?.get("no_followup").await?
                };
                mv.set("no_followup", no_followup).await?;
            } else {
                mv.set("no_followup", Value::Bool(true)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_no_followup(self)` (account_move.py:2585).
    pub async fn _inverse_no_followup(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for mv in recs.iter() {
            if is_invoice(&mv, false).await? {
                let no_followup = mv.get("no_followup").await?;
                mv.recs("line_ids")
                    .await?
                    .filtered(|line| {
                        Box::pin(async move {
                            let account_type = line.get("account_type").await?.to_string();
                            Ok(account_type == "asset_receivable" || account_type == "liability_payable")
                        })
                    })
                    .await?
                    .set("no_followup", no_followup)
                    .await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_document_tax_mode(self)` (account_move.py:2593),
    /// `@api.depends('company_id', 'move_type')`.
    pub async fn _compute_document_tax_mode(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for mv in recs.iter() {
            if !is_invoice(&mv, true).await? {
                mv.set("document_tax_mode", Value::Null).await?;
            } else if !mv.get("document_tax_mode").await?.is_truthy() {
                // `company = move.company_id or self.env.company`
                let company = mv.recs("company_id").await?;
                let company = if company.is_empty() { recs.env().company().await? } else { company };
                let mode = company.get("account_price_include").await?;
                mv.set("document_tax_mode", mode).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_invoice_cash_rounding_id(self)` (account_move.py:2602),
    /// `@api.depends('currency_id', 'partner_id.category_id', 'preferred_payment_method_line_id')`.
    pub async fn _compute_invoice_cash_rounding_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let sale_moves = recs
            .filtered(|mv| {
                Box::pin(async move {
                    Ok(is_sale_document(&mv, true).await? && mv.get("state").await? == v!("draft"))
                })
            })
            .await?;
        if sale_moves.is_empty() {
            return Ok(Ret::None);
        }
        let cash_rounding_model = recs.model("account.cash.rounding");
        // `*CashRounding._check_company_domain(sale_moves.company_id)`
        let check_company_domain = call_value(
            cash_rounding_model
                .call("_check_company_domain", &[ids_value(&sale_moves.recs("company_id").await?)], &Object::new())
                .await?,
        );
        let mut domain: Vec<Value> = check_company_domain.as_slice().unwrap_or(&[]).to_vec();
        domain.push(v!("|"));
        domain.push(v!("|"));
        domain.push(v!(["currency_ids", "in", sale_moves.recs("currency_id").await?.int_ids()?]));
        domain.push(v!([
            "partner_category_ids",
            "in",
            sale_moves.recs("partner_id").await?.recs("category_id").await?.int_ids()?
        ]));
        domain.push(v!([
            "payment_method_line_ids",
            "in",
            sale_moves.recs("preferred_payment_method_line_id").await?.int_ids()?
        ]));
        let cash_roundings = cash_rounding_model.search(&Value::Array(domain), 0, None, None).await?;
        if cash_roundings.is_empty() {
            return Ok(Ret::None);
        }
        for mv in sale_moves.iter() {
            let move_company = mv.recs("company_id").await?;
            let move_currency = mv.recs("currency_id").await?;
            let partner_categories = mv.recs("partner_id").await?.recs("category_id").await?;
            let preferred_line = mv.recs("preferred_payment_method_line_id").await?;
            let mut found: Option<Records> = None;
            for cash_rounding in cash_roundings.iter() {
                let company = cash_rounding.recs("company_id").await?;
                let currencies = cash_rounding.recs("currency_ids").await?;
                let partner_categories_of_rounding = cash_rounding.recs("partner_category_ids").await?;
                let payment_method_lines = cash_rounding.recs("payment_method_line_ids").await?;
                let matches = (company.is_empty() || company == move_company)
                    && (currencies.is_empty() || move_currency.ids().iter().any(|id| currencies.ids().contains(id)))
                    && (partner_categories_of_rounding.is_empty()
                        || !partner_categories.intersect(&partner_categories_of_rounding)?.is_empty())
                    && (payment_method_lines.is_empty()
                        || preferred_line.ids().iter().any(|id| payment_method_lines.ids().contains(id)));
                if matches {
                    found = Some(cash_rounding);
                    break;
                }
            }
            let invoice_cash_rounding_id = match found {
                Some(cash_rounding) => ids_value(&cash_rounding),
                None => Value::Bool(false),
            };
            mv.set("invoice_cash_rounding_id", invoice_cash_rounding_id).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_alerts(self)` (account_move.py:2630).
    pub async fn _get_alerts(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let mut alerts = Object::new();
        let has_account_group = call_value(
            recs.env()
                .user()
                .call(
                    "has_groups",
                    &[v!("account.group_account_readonly,account.group_account_invoice")],
                    &Object::new(),
                )
                .await?,
        )
        .is_truthy();

        let state = recs.get("state").await?.to_string();
        if state == "draft" {
            let tax_lock_date_message = recs.get("tax_lock_date_message").await?;
            if has_account_group && tax_lock_date_message.is_truthy() {
                let mut alert = Object::new();
                alert.insert("level".to_string(), v!("warning"));
                alert.insert("message".to_string(), tax_lock_date_message);
                alerts.insert("account_tax_lock_date".to_string(), Value::Object(alert));
            }
            let auto_post = recs.get("auto_post").await?.to_string();
            if auto_post == "at_date" {
                let date = recs.get("date").await?;
                let message = format!(
                    "This move is configured to be posted automatically at the accounting date: {}.",
                    format_date_env(recs, &date).await?,
                );
                let mut alert = Object::new();
                alert.insert("level".to_string(), v!("info"));
                alert.insert("message".to_string(), Value::from(message));
                alerts.insert("account_auto_post_at_date".to_string(), Value::Object(alert));
            }
            if auto_post == "yearly" || auto_post == "quarterly" || auto_post == "monthly" {
                // `dict(self._fields['auto_post']._description_selection(self.env))`
                let auto_post_field = recs.class().get_field("auto_post")?;
                let selection = selection_description_selection(auto_post_field, recs).await?;
                let translated_frequency = selection
                    .iter()
                    .find(|(value, _)| value == &auto_post)
                    .map(|(_, label)| label.clone())
                    .unwrap_or_else(|| auto_post.clone());
                let date = recs.get("date").await?;
                let mut message = format!(
                    "Auto-posting enabled: {translated_frequency}. Next accounting date: {}.",
                    format_date_env(recs, &date).await?,
                );
                let auto_post_until = recs.get("auto_post_until").await?;
                if auto_post_until.is_truthy() {
                    message.push_str(" ");
                    message.push_str(&format!(
                        "The recurrence will end on {} (included).",
                        format_date_env(recs, &auto_post_until).await?,
                    ));
                }
                let mut alert = Object::new();
                alert.insert("level".to_string(), v!("info"));
                alert.insert("message".to_string(), Value::from(message));
                alerts.insert("account_auto_post_on_period".to_string(), Value::Object(alert));
            }
            if is_purchase_document(recs, true).await? {
                let zero_lines = recs
                    .recs("invoice_line_ids")
                    .await?
                    .filtered(|line| {
                        Box::pin(async move {
                            Ok(line.get("price_total").await?.to_f64().unwrap_or(1.0) == 0.0)
                        })
                    })
                    .await?;
                if zero_lines.len() >= 2 {
                    let mut alert = Object::new();
                    alert.insert("level".to_string(), v!("info"));
                    alert.insert("message".to_string(), v!("We've noticed some empty lines on your invoice."));
                    alert.insert("action_text".to_string(), v!("Remove empty lines"));
                    alert.insert(
                        "action_call".to_string(),
                        Value::Tuple(vec![
                            v!("account.move.line"),
                            v!("unlink"),
                            Value::from_vec(zero_lines.int_ids()?),
                        ]),
                    );
                    alerts.insert("account_remove_empty_lines".to_string(), Value::Object(alert));
                }
            }
        }

        let is_being_sent = recs.get("is_being_sent").await?.is_truthy();
        if is_being_sent {
            let mut alert = Object::new();
            alert.insert("level".to_string(), v!("info"));
            alert.insert("message".to_string(), v!("This invoice is being sent in the background."));
            alerts.insert("account_is_being_sent".to_string(), Value::Object(alert));
        }
        let partner_credit_warning = recs.get("partner_credit_warning").await?;
        if has_account_group && partner_credit_warning.is_truthy() {
            let mut alert = Object::new();
            alert.insert("level".to_string(), v!("warning"));
            alert.insert("message".to_string(), partner_credit_warning);
            alerts.insert("account_partner_credit_warning".to_string(), Value::Object(alert));
        }
        let abnormal_amount_warning = recs.get("abnormal_amount_warning").await?;
        if abnormal_amount_warning.is_truthy() {
            let mut alert = Object::new();
            alert.insert("level".to_string(), v!("warning"));
            alert.insert("message".to_string(), abnormal_amount_warning);
            alerts.insert("account_abnormal_amount_warning".to_string(), Value::Object(alert));
        }
        let abnormal_date_warning = recs.get("abnormal_date_warning").await?;
        if abnormal_date_warning.is_truthy() {
            let mut alert = Object::new();
            alert.insert("level".to_string(), v!("warning"));
            alert.insert("message".to_string(), abnormal_date_warning);
            alerts.insert("account_abnormal_date_warning".to_string(), Value::Object(alert));
        }

        Ok(Ret::Value(Value::Object(alerts)))
    }
}

method! {
    /// `_search_reconciled_payment_ids(self, operator, value)` (account_move.py:2708).
    pub async fn _search_reconciled_payment_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator = p.get("operator", String::new())?;
        let value = p.get("value", Value::Null)?;
        p.done()?;
        if operator != "in" && operator != "=" {
            // Python: `return NotImplemented`
            return Err(OdooError::internal(format!(
                "TypeError: unsupported operator {operator:?} for _search_reconciled_payment_ids"
            )));
        }
        let payments = recs.model("account.payment").browse(ids_of_value(&value));
        let invoices = payments.recs("reconciled_invoice_ids").await?;
        let bills = payments.recs("reconciled_bill_ids").await?;
        let all = invoices.union_one(&bills)?;
        // `[('id', 'in', (payments.reconciled_invoice_ids | payments.reconciled_bill_ids).ids)]`
        Ok(Ret::Value(Value::from_vec(vec![
            Value::from("id"),
            Value::from("in"),
            Value::from_vec(all.int_ids()?),
        ])))
    }
}
