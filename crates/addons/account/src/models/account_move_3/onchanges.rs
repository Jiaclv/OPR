//! The onchange methods of `AccountMove`
//! (`odoo/addons/account/models/account_move.py` lines 2831-2962).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::helpers::{call_value, ids_of_value, ids_value, is_invoice};

method! {
    /// `_onchange_date(self)` (account_move.py:2832), `@api.onchange('date')`.
    pub async fn _onchange_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if !is_invoice(recs, true).await? {
            recs.recs("line_ids").await?.call("_inverse_amount_currency", &[], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_invoice_vendor_bill(self)` (account_move.py:2837),
    /// `@api.onchange('invoice_vendor_bill_id')`.
    pub async fn _onchange_invoice_vendor_bill(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let invoice_vendor_bill_id = recs.recs("invoice_vendor_bill_id").await?;
        if !invoice_vendor_bill_id.is_empty() {
            // Copy invoice lines.
            let mut invoice_line_ids = recs.recs("invoice_line_ids").await?;
            for line in invoice_vendor_bill_id.recs("invoice_line_ids").await?.iter() {
                let copied_data = call_value(line.call("copy_data", &[], &Object::new()).await?);
                let copied_vals = copied_data
                    .idx(0)
                    .cloned()
                    .ok_or_else(|| OdooError::internal("list index out of range (copy_data()[0])"))?;
                // `self.env['account.move.line'].new(copied_vals)`
                let new_line = recs
                    .model("account.move.line")
                    .new_record(Object::from_value(&copied_vals)?, None, None)
                    .await?;
                invoice_line_ids = invoice_line_ids.concat_one(&new_line)?;
                recs.set("invoice_line_ids", ids_value(&invoice_line_ids)).await?;
            }

            if recs.recs("currency_id").await? != invoice_vendor_bill_id.recs("currency_id").await? {
                recs.set("currency_id", ids_value(&invoice_vendor_bill_id.recs("currency_id").await?)).await?;
            }
            recs.set(
                "fiscal_position_id",
                ids_value(&invoice_vendor_bill_id.recs("fiscal_position_id").await?),
            )
            .await?;

            // Reset
            recs.set("invoice_vendor_bill_id", Value::Bool(false)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_fpos_id_show_update_fpos(self)` (account_move.py:2852),
    /// `@api.onchange('fiscal_position_id')`.
    pub async fn _onchange_fpos_id_show_update_fpos(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // `self.line_ids and self._origin.fiscal_position_id != self.fiscal_position_id`
        let line_ids = recs.recs("line_ids").await?;
        let show = !line_ids.is_empty()
            && recs.origin().recs("fiscal_position_id").await? != recs.recs("fiscal_position_id").await?;
        recs.set("show_update_fpos", Value::from(show)).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_partner_id(self)` (account_move.py:2856), `@api.onchange('partner_id')`.
    pub async fn _onchange_partner_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // `self = self.with_company((self.journal_id.company_id or
        //  self.env.company)._accessible_branches()[:1])`
        let journal_company = recs.recs("journal_id").await?.recs("company_id").await?;
        let company = if journal_company.is_empty() {
            recs.env().company().await?
        } else {
            journal_company
        };
        let accessible_branches = call_value(
            company.call("_accessible_branches", &[], &Object::new()).await?,
        );
        let branches = recs
            .model("res.company")
            .browse(ids_of_value(&accessible_branches))
            .slice(0, Some(1));
        let recs = recs.with_company(&branches).await?;

        if !recs.recs("partner_id").await?.is_empty() {
            let partner = recs.recs("partner_id").await?;
            let rec_account = partner.recs("property_account_receivable_id").await?;
            let pay_account = partner.recs("property_account_payable_id").await?;
            if rec_account.is_empty() && pay_account.is_empty() {
                // `action = self.env.ref('account.action_account_config')` — the
                // default `raise_if_not_found=False`
                let action = recs.env().ref_("account.action_account_config", false).await?;
                let action_id = match action {
                    Some(action) => action.id()?.to_value(),
                    // Python: `action.id` of a missing ref is `False`
                    None => Value::Bool(false),
                };
                let msg = "Cannot find a chart of accounts for this company, You should configure it. \nPlease go to Account Configuration.";
                // Python raises `RedirectWarning(msg, action.id, 'Go to the
                // configuration panel')` — a `UserError` subclass carrying the
                // action; the port's `OdooError` has no redirect variant, so
                // the message is raised as a user error and the action payload
                // is dropped (see the status file).
                let _ = action_id;
                return Err(OdooError::user(msg));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_name_warning(self)` (account_move.py:2868),
    /// `@api.onchange('name', 'highest_name')`.
    pub async fn _onchange_name_warning(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let name_value = recs.get("name").await?;
        let name = name_value.as_str().unwrap_or("");
        let highest_name_value = recs.get("highest_name").await?;
        // `self.name <= (self.highest_name or '')`
        let highest_name = highest_name_value.as_str().unwrap_or("");
        let document_sequence_editable = recs.get("document_sequence_editable").await?.is_truthy();
        if name_value.is_truthy() && name != "/" && name <= highest_name && !document_sequence_editable {
            recs.set("show_name_warning", Value::Bool(true)).await?;
        } else {
            recs.set("show_name_warning", Value::Bool(false)).await?;
        }

        let origin_name_value = recs.origin().get("name").await?;
        let mut origin_name = origin_name_value.as_str().unwrap_or("").to_string();
        if origin_name.is_empty() || origin_name == "/" {
            origin_name = highest_name.to_string();
        }
        let date = recs.get("date").await?;
        let journal = recs.recs("journal_id").await?;
        let same_context = !name.is_empty()
            && name != "/"
            && !origin_name.is_empty()
            && origin_name != "/"
            && date == recs.origin().get("date").await?
            && journal == recs.origin().recs("journal_id").await?;
        if same_context {
            // `new_format, new_format_values = self._get_sequence_format_param(self.name)`
            let (new_format, new_format_values) = sequence_format_param(recs, &name).await?;
            let (origin_format, origin_format_values) = sequence_format_param(recs, &origin_name).await?;
            // `dict(new_format_values, year=0, month=0, seq=0) !=
            //  dict(origin_format_values, year=0, month=0, seq=0)`
            let without_counters = |values: &Object| {
                let mut stripped = values.clone();
                for key in ["year", "month", "seq"] {
                    stripped.insert(key.to_string(), Value::Int(0));
                }
                stripped
            };
            let format_changed = new_format != origin_format
                || without_counters(&new_format_values) != without_counters(&origin_format_values);
            if format_changed {
                let changed = format!("It was previously '{origin_name}' and it is now '{name}'.");
                let reset = call_value(
                    recs.call("_deduce_sequence_number_reset", &[Value::from(name)], &Object::new())
                        .await?,
                )
                .to_string();
                let detected_template = match reset.as_str() {
                    "month" => {
                        "The sequence will restart at 1 at the start of every month.\nThe year detected here is '{year}' and the month is '{month}'.\nThe incrementing number in this case is '{formatted_seq}'."
                    }
                    "year" => {
                        "The sequence will restart at 1 at the start of every year.\nThe year detected here is '{year}'.\nThe incrementing number in this case is '{formatted_seq}'."
                    }
                    "year_range" => {
                        "The sequence will restart at 1 at the start of every financial year.\nThe financial start year detected here is '{year}'.\nThe financial end year detected here is '{year_end}'.\nThe incrementing number in this case is '{formatted_seq}'."
                    }
                    "year_range_month" => {
                        "The sequence will restart at 1 at the start of every month.\nThe financial start year detected here is '{year}'.\nThe financial end year detected here is '{year_end}'.\nThe month detected here is '{month}'.\nThe incrementing number in this case is '{formatted_seq}'."
                    }
                    _ => {
                        "The sequence will never restart.\nThe incrementing number in this case is '{formatted_seq}'."
                    }
                };
                // `new_format_values['formatted_seq'] =
                //  "{seq:0{seq_length}d}".format(**new_format_values)`
                let seq = new_format_values.get("seq").and_then(Value::to_i64).unwrap_or(0);
                let seq_length = new_format_values.get("seq_length").and_then(Value::to_i64).unwrap_or(0);
                let formatted_seq = format!("{:0width$}", seq, width = seq_length as usize);
                let mut interpolation = new_format_values.clone();
                interpolation.insert("formatted_seq".to_string(), Value::from(formatted_seq.clone()));
                let detected = detected_template
                    .replace("{year}", &interpolation_string(&interpolation, "year"))
                    .replace("{year_end}", &interpolation_string(&interpolation, "year_end"))
                    .replace("{month}", &interpolation_string(&interpolation, "month"))
                    .replace("{formatted_seq}", &formatted_seq);
                let mut warning = Object::new();
                warning.insert("title".to_string(), v!("The sequence format has changed."));
                warning.insert("message".to_string(), Value::from(format!("{changed}\n\n{detected}")));
                let mut result = Object::new();
                result.insert("warning".to_string(), Value::Object(warning));
                return Ok(Ret::Value(Value::Object(result)));
            }
        }
        Ok(Ret::None)
    }
}

/// `self._get_sequence_format_param(name)` (the `sequence.mixin` method, base
/// addon): `(format, values_dict)` through the dynamic dispatch.
async fn sequence_format_param(recs: &Records, name: &str) -> OdooResult<(String, Object)> {
    let ret = recs
        .call("_get_sequence_format_param", &[Value::from(name)], &Object::new())
        .await?;
    let value = call_value(ret);
    let format = value.idx(0).map(Value::to_string).unwrap_or_default();
    let values = value
        .idx(1)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    Ok((format, values))
}

/// `%(key)s` of the `detected` templates: the string of the named value
/// (Python's `%(key)s` keeps `None` as `"None"` through the `%` operator).
fn interpolation_string(values: &Object, key: &str) -> String {
    values.get(key).map(Value::to_string).unwrap_or_else(|| "None".to_string())
}

method! {
    /// `_onchange_journal_id(self)` (account_move.py:2936), `@api.onchange('journal_id')`.
    pub async fn _onchange_journal_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if !recs.get("document_sequence_editable").await?.is_truthy() {
            recs.set("name", Value::Bool(false)).await?;
            recs.call("_compute_name", &[], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_document_tax_mode(self)` (account_move.py:2942),
    /// `@api.onchange('document_tax_mode')`.
    pub async fn _onchange_document_tax_mode(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for mv in recs.iter() {
            // Managed here due to limitations of the account.move.line model in
            // handling related fields: the lines being edited keep the mode of
            // the previous value, so their totals are not recomputed.
            let mode = mv.get("document_tax_mode").await?;
            for line in mv.recs("invoice_line_ids").await?.iter() {
                line.set("document_tax_mode", mode.clone()).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_ineffective_cash_rounding(self)` (account_move.py:2951),
    /// `@api.onchange('invoice_cash_rounding_id', 'tax_totals')`.
    pub async fn _onchange_ineffective_cash_rounding(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let cash_rounding = recs.recs("invoice_cash_rounding_id").await?;
        let tax_totals = recs.get("tax_totals").await?;
        let total_amount_currency = tax_totals
            .as_object()
            .and_then(|totals| totals.get("total_amount_currency"))
            .and_then(Value::to_f64)
            .unwrap_or(0.0);
        // `cash_rounding.strategy == 'biggest_tax'` reads as `False` on an
        // empty recordset, like Python
        let strategy_biggest = !cash_rounding.is_empty()
            && cash_rounding.get("strategy").await? == v!("biggest_tax");
        if strategy_biggest {
            // `self.currency_id.is_zero(cash_rounding.compute_difference(
            //  self.currency_id, total_amount_currency))`
            let currency = recs.recs("currency_id").await?;
            let difference = call_value(
                cash_rounding
                    .call(
                        "compute_difference",
                        &[ids_value(&currency), Value::from(total_amount_currency)],
                        &Object::new(),
                    )
                    .await?,
            )
            .to_f64()
            .unwrap_or(0.0);
            let is_zero = call_value(
                currency.call("is_zero", &[Value::from(difference)], &Object::new()).await?,
            )
            .is_truthy();
            if !is_zero {
                let mut warning = Object::new();
                warning.insert("title".to_string(), v!("No rounding applied"));
                warning.insert("message".to_string(), v!("This document has no tax amount to adjust."));
                warning.insert("type".to_string(), v!("notification"));
                let mut result = Object::new();
                result.insert("warning".to_string(), Value::Object(warning));
                return Ok(Ret::Value(Value::Object(result)));
            }
        }
        Ok(Ret::None)
    }
}
