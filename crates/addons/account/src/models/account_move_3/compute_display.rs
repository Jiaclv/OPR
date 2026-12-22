//! The display computes of `AccountMove`
//! (`odoo/addons/account/models/account_move.py` lines 1998-2192): the cancel
//! request, the vendor-bill visibility, the partner display info, the bank
//! partner, the tax lock date banner, the tax country, the narration and the
//! partner credit warning.

use odoo::prelude::*;
use odoo_orm::fields_temporal::date_context_today;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_orm::records::ContextReplace;
use odoo_tools::mail::is_html_empty;

use super::helpers::{
    call_value, format_lang_env, groupby_field, ids_of_value, ids_value, is_inbound, is_invoice,
    is_sale_document,
};

method! {
    /// `_need_cancel_request(self)` (account_move.py:1998): hook allowing a
    /// localization to prevent the user to reset draft an invoice that has
    /// been already sent to the government and thus, must remain untouched
    /// except if its cancellation is approved.
    ///
    /// :return: True if the cancel button is displayed instead of draft
    ///          button, False otherwise.
    pub async fn _need_cancel_request(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        Ok(Ret::Value(Value::Bool(false)))
    }
}

method! {
    /// `_compute_need_cancel_request(self)` (account_move.py:2008),
    /// `@api.depends('country_code')`.
    pub async fn _compute_need_cancel_request(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for mv in recs.iter() {
            let need = call_value(mv.call("_need_cancel_request", &[], &Object::new()).await?);
            mv.set("need_cancel_request", need).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_show_invoice_vendor_bill(self)` (account_move.py:2013),
    /// `@api.depends('state', 'move_type')`.
    pub async fn _compute_show_invoice_vendor_bill(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for mv in recs.iter() {
            let state = mv.get("state").await?.to_string();
            let move_type = mv.get("move_type").await?.to_string();
            let show = state == "draft" && (move_type == "in_invoice" || move_type == "in_refund");
            mv.set("show_invoice_vendor_bill", Value::from(show)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_invoice_partner_display_info(self)` (account_move.py:2018),
    /// `@api.depends('partner_id', 'invoice_source_email', 'partner_id.complete_name')`.
    pub async fn _compute_invoice_partner_display_info(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let env_lang = recs.env().lang().await?;
        for mv in recs.iter() {
            // `move.partner_id.with_context({'lang': self.env.lang}).display_name`
            let mut context = Object::new();
            if let Some(lang) = &env_lang {
                context.insert("lang".to_string(), Value::from(lang.clone()));
            }
            let partner = mv.recs("partner_id").await?.with_context(ContextReplace(context));
            let mut vendor_display_name = partner.get("display_name").await?;
            if !vendor_display_name.is_truthy() {
                let source_email = mv.get("invoice_source_email").await?;
                if source_email.is_truthy() {
                    vendor_display_name = Value::from(format!("@From: {}", source_email.to_string()));
                } else {
                    // `move.sudo().create_uid.name or self.env.user.name`
                    let create_uid_name = mv
                        .sudo(true)
                        .recs("create_uid")
                        .await?
                        .get("name")
                        .await?;
                    let user_name = recs.env().user().get("name").await?;
                    let creator = if create_uid_name.is_truthy() { create_uid_name } else { user_name };
                    vendor_display_name = Value::from(format!("#Created by: {}", creator.to_string()));
                }
            }
            mv.set("invoice_partner_display_name", vendor_display_name).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_invoice_filter_type_domain(self)` (account_move.py:2029),
    /// `@api.depends('move_type')`.
    pub async fn _compute_invoice_filter_type_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for mv in recs.iter() {
            let move_type = mv.get("move_type").await?;
            let domain = call_value(
                recs.call("_get_invoice_filter_type_domain", &[move_type], &Object::new()).await?,
            );
            mv.set("invoice_filter_type_domain", domain).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_bank_partner_id(self)` (account_move.py:2034),
    /// `@api.depends('commercial_partner_id', 'company_id', 'move_type')`.
    pub async fn _compute_bank_partner_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for mv in recs.iter() {
            let bank_partner_id = if is_inbound(&mv, false).await? {
                ids_value(&mv.recs("company_id").await?.recs("partner_id").await?)
            } else {
                ids_value(&mv.recs("commercial_partner_id").await?)
            };
            mv.set("bank_partner_id", bank_partner_id).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_tax_lock_date_message(self)` (account_move.py:2043),
    /// `@api.depends('date', 'line_ids.debit', ..., 'invoice_line_ids.tax_tag_ids')`.
    pub async fn _compute_tax_lock_date_message(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for mv in recs.iter() {
            let date = mv.get("date").await?;
            let accounting_date = if date.is_truthy() {
                date
            } else {
                Value::from(date_context_today(&mv, None).await?)
            };
            let affects_tax_report = call_value(
                mv.call("_affect_tax_report", &[], &Object::new()).await?,
            );
            let message = call_value(
                mv.call(
                    "_get_lock_date_message",
                    &[accounting_date, affects_tax_report],
                    &Object::new(),
                )
                .await?,
            );
            mv.set("tax_lock_date_message", message).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_display_inactive_currency_warning(self)` (account_move.py:2050),
    /// `@api.depends('currency_id')`.
    pub async fn _compute_display_inactive_currency_warning(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // `for move in self.with_context(active_test=False)`
        let inactive_context = vals! {"active_test": false};
        for mv in recs.with_context(inactive_context).iter() {
            let state = mv.get("state").await?.to_string();
            let currency = mv.recs("currency_id").await?;
            // `move.currency_id and not move.currency_id.active`
            let warning = state == "draft"
                && !currency.is_empty()
                && !currency.get("active").await?.is_truthy();
            mv.set("display_inactive_currency_warning", Value::from(warning)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_tax_country_id(self)` (account_move.py:2055),
    /// `@api.depends('company_id.account_fiscal_country_id', 'fiscal_position_id',
    ///  'fiscal_position_id.country_id', 'fiscal_position_id.foreign_vat')`.
    pub async fn _compute_tax_country_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.fetch(Some(&["fiscal_position_id", "company_id"])).await?;
        let foreign_vat_records = recs
            .filtered(|record| {
                Box::pin(async move {
                    Ok(record.recs("fiscal_position_id").await?.get("foreign_vat").await?.is_truthy())
                })
            })
            .await?;
        // `for fiscal_position_id, record_group in groupby(foreign_vat_records,
        //  key=lambda r: r.fiscal_position_id)`
        for (fiscal_position_id, group) in groupby_field(&foreign_vat_records, "fiscal_position_id").await? {
            let country_id = recs
                .model("account.fiscal.position")
                .browse(ids_of_value(&fiscal_position_id))
                .get("country_id")
                .await?;
            set_grouped_tax_country_id(recs, &group, country_id).await?;
        }
        // `for company_id, record_group in groupby((self - foreign_vat_records),
        //  key=lambda r: r.company_id)`
        let other_records = recs.difference(&foreign_vat_records)?;
        for (company_id, group) in groupby_field(&other_records, "company_id").await? {
            let country_id = recs
                .model("res.company")
                .browse(ids_of_value(&company_id))
                .get("account_fiscal_country_id")
                .await?;
            set_grouped_tax_country_id(recs, &group, country_id).await?;
        }
        Ok(Ret::None)
    }
}

/// `self.env['account.move'].concat(record_group).tax_country_id = value`
/// (account_move.py:2059/2061): the group's records (stored or under
/// construction) get the same `tax_country_id`.
async fn set_grouped_tax_country_id(recs: &Records, group: &[Records], country_id: Value) -> OdooResult<()> {
    let ids: Vec<Id> = group.iter().flat_map(|record| record.ids().iter().cloned()).collect();
    recs.model("account.move").browse(ids).set("tax_country_id", country_id).await
}

method! {
    /// `_compute_tax_country_code(self)` (account_move.py:2064),
    /// `@api.depends('tax_country_id')`.
    pub async fn _compute_tax_country_code(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for record in recs.iter() {
            let country = record.recs("tax_country_id").await?;
            // an empty many2one reads as `False`, like Python
            let code = if country.is_empty() {
                Value::Bool(false)
            } else {
                country.get("code").await?
            };
            record.set("tax_country_code", code).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_has_reconciled_entries(self)` (account_move.py:2069),
    /// `@api.depends('line_ids')`.
    pub async fn _compute_has_reconciled_entries(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for mv in recs.iter() {
            let ret = mv.recs("line_ids").await?.call("_reconciled_lines", &[], &Object::new()).await?;
            // `_reconciled_lines` returns a recordset in Python; the port reads
            // its length through either result shape
            let len = match ret {
                Ret::Records(lines) => lines.len(),
                Ret::Value(value) => value.len().unwrap_or(0),
                Ret::None => 0,
            };
            mv.set("has_reconciled_entries", Value::from(len > 1)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_show_reset_to_draft_button(self)` (account_move.py:2074),
    /// `@api.depends('state', 'inalterable_hash')`.
    pub async fn _compute_show_reset_to_draft_button(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for mv in recs.iter() {
            let state = mv.get("state").await?.to_string();
            let inalterable_hash = mv.get("inalterable_hash").await?;
            let need_cancel_request = mv.get("need_cancel_request").await?;
            let show = !inalterable_hash.is_truthy()
                && (state == "cancel" || (state == "posted" && !need_cancel_request.is_truthy()));
            mv.set("show_reset_to_draft_button", Value::from(show)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_access_url(self)` (account_move.py:2082): EXTENDS portal
    /// portal.mixin.
    pub async fn _compute_access_url(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        cx.call_super(recs, args, kwargs).await?;
        for mv in recs
            .filtered(|mv| {
                Box::pin(async move { Ok(is_invoice(&mv, false).await?) })
            })
            .await?
            .iter()
        {
            // `'/my/invoices/%s' % (move.id)`
            let id = mv.id()?.to_value();
            mv.set("access_url", Value::from(format!("/my/invoices/{}", id.to_string()))).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_narration(self)` (account_move.py:2088),
    /// `@api.depends('move_type', 'partner_id', 'company_id')`.
    pub async fn _compute_narration(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let use_invoice_terms = call_value(
            recs.model("ir.config_parameter")
                .sudo(true)
                .call("get_bool", &[v!("account.use_invoice_terms")], &Object::new())
                .await?,
        )
        .is_truthy();
        let invoice_to_update_terms = recs
            .filtered(|mv| {
                Box::pin(async move {
                    Ok(use_invoice_terms && is_sale_document(&mv, true).await?)
                })
            })
            .await?;
        for mv in invoice_to_update_terms.iter() {
            // `lang = move.partner_id.lang or self.env.user.lang`
            let partner_lang = mv.recs("partner_id").await?.get("lang").await?;
            let user_lang = recs.env().user().get("lang").await?;
            let lang = if partner_lang.is_truthy() { partner_lang } else { user_lang };
            let company = mv.recs("company_id").await?;
            let terms_type = company.get("terms_type").await?.to_string();
            let narration = if terms_type != "html" {
                // `move.company_id.with_context(lang=lang).invoice_terms if not
                //  is_html_empty(move.company_id.invoice_terms) else ''`
                let invoice_terms = company.get("invoice_terms").await?;
                let terms_str = invoice_terms.as_str();
                if !is_html_empty(terms_str) {
                    let mut context = Object::new();
                    context.insert("lang".to_string(), lang);
                    company.with_context(context).get("invoice_terms").await?
                } else {
                    Value::from("")
                }
            } else {
                // `baseurl = self.env.company.get_base_url() + '/terms'`
                let baseurl = format!("{}/terms", recs.env().company().await?.get_base_url().await?);
                Value::from(format!("Terms & Conditions: {baseurl}"))
            };
            // `move.narration = narration or False`
            let narration = if narration.is_truthy() { narration } else { Value::Bool(false) };
            mv.set("narration", narration).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_narration(self)` (account_move.py:2102).
    pub async fn _inverse_narration(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for mv in recs.iter() {
            let narration = mv.get("narration").await?;
            let updated = call_value(
                recs.call("_set_links_to_new_tab", &[narration], &Object::new()).await?,
            );
            mv.set("narration", updated).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_partner_credit_warning_exclude_amount(self)` (account_move.py:2106):
    /// to extend in module 'sale'; see there for details.
    pub async fn _get_partner_credit_warning_exclude_amount(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        Ok(Ret::Value(Value::from(0)))
    }
}

method! {
    /// `_compute_partner_credit_warning(self)` (account_move.py:2112),
    /// `@api.depends('company_id', 'partner_id', 'tax_totals', 'currency_id')`.
    pub async fn _compute_partner_credit_warning(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for mv in recs.iter() {
            let mv = mv.with_company(&mv.recs("company_id").await?).await?;
            mv.set("partner_credit_warning", Value::from("")).await?;
            // `move.state == 'draft' and move.move_type == 'out_invoice' and
            //  move.company_id.account_use_credit_limit`
            let state = mv.get("state").await?.to_string();
            let move_type = mv.get("move_type").await?.to_string();
            let show_warning = state == "draft"
                && move_type == "out_invoice"
                && mv.recs("company_id").await?.get("account_use_credit_limit").await?.is_truthy();
            if show_warning {
                // `total_field = 'total_amount_currency' if
                //  move.currency_id == move.company_currency_id else 'total_amount'`
                let total_field = if mv.recs("currency_id").await? == mv.recs("company_currency_id").await? {
                    "total_amount_currency"
                } else {
                    "total_amount"
                };
                let tax_totals = mv.get("tax_totals").await?;
                let current_amount = tax_totals
                    .as_object()
                    .and_then(|totals| totals.get(total_field))
                    .cloned()
                    .ok_or_else(|| OdooError::internal(format!("KeyError: tax_totals[{total_field:?}]")))?;
                let exclude_amount = call_value(
                    mv.call("_get_partner_credit_warning_exclude_amount", &[], &Object::new()).await?,
                );
                let warning = call_value(
                    recs.call(
                        "_build_credit_warning_message",
                        &[ids_value(&mv)],
                        &vals! {
                            "current_amount": current_amount,
                            "exclude_amount": exclude_amount,
                        },
                    )
                    .await?,
                );
                mv.set("partner_credit_warning", warning).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_build_credit_warning_message(self, record, current_amount=0.0,
    ///  exclude_current=False, exclude_amount=0.0)` (account_move.py:2128):
    /// build the warning message that will be displayed in a yellow banner on
    /// top of the current record if the partner exceeds a credit limit (set on
    /// the company or the partner itself).
    ///
    /// :param record:                  The record where the warning will appear
    ///                                 (Invoice, Sales Order...).
    /// :param float current_amount:    The partner's outstanding credit amount
    ///                                 from the current document.
    /// :param bool exclude_current:    DEPRECATED in favor of parameter
    ///                                 `exclude_amount`: Whether to exclude
    ///                                 `current_amount` from the credit to
    ///                                 invoice.
    /// :param float exclude_amount:    The amount to subtract from the partner's
    ///                                 `credit_to_invoice`. Consider the
    ///                                 warning on a draft invoice created from
    ///                                 a sales order. After confirming the
    ///                                 invoice the (partial) amount (on the
    ///                                 invoice) stemming from sales orders will
    ///                                 be substracted from the
    ///                                 `credit_to_invoice`. This will reduce
    ///                                 the total credit of the partner. This
    ///                                 parameter is used to reflect this
    ///                                 amount.
    /// :return:                        The warning message to be showed.
    /// :rtype: str
    pub async fn _build_credit_warning_message(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let record_value = p.get("record", Value::Null)?;
        let current_amount = p.get("current_amount", 0.0)?;
        let _exclude_current = p.get("exclude_current", false)?;
        let exclude_amount = p.get("exclude_amount", 0.0)?;
        p.done()?;
        // `record` travels as ids on the caller's model (the dynamic-call
        // convention; every in-tree caller passes an account.move)
        let record = recs.model(recs.model_name()).browse(ids_of_value(&record_value));
        let partner_id = record.recs("partner_id").await?.recs("commercial_partner_id").await?;
        let credit_to_invoice = partner_id.get("credit_to_invoice").await?.to_f64().unwrap_or(0.0) - exclude_amount;
        let total_credit =
            partner_id.get("credit").await?.to_f64().unwrap_or(0.0) + credit_to_invoice + current_amount;
        let credit_limit = partner_id.get("credit_limit").await?.to_f64().unwrap_or(0.0);
        if credit_limit == 0.0 || total_credit <= credit_limit {
            return Ok(Ret::Value(Value::from("")));
        }
        // `formatLang(self.env, partner_id.credit_limit,
        //  currency_obj=record.company_id.currency_id)`
        let record_company_currency = record.recs("company_id").await?.recs("currency_id").await?;
        let credit_limit_formatted =
            format_lang_env(recs, credit_limit, Some(&record_company_currency)).await?;
        let partner_name = partner_id.get("name").await?.to_string();
        let msg = format!("{partner_name} has reached its credit limit of: {credit_limit_formatted}");
        let total_credit_formatted =
            format_lang_env(recs, total_credit, Some(&record_company_currency)).await?;
        if credit_to_invoice > 0.0 && current_amount > 0.0 {
            Ok(Ret::Value(Value::from(format!(
                "{msg}\nTotal amount due (including sales orders and this document): {total_credit_formatted}"
            ))))
        } else if credit_to_invoice > 0.0 {
            Ok(Ret::Value(Value::from(format!(
                "{msg}\nTotal amount due (including sales orders): {total_credit_formatted}"
            ))))
        } else if current_amount > 0.0 {
            Ok(Ret::Value(Value::from(format!(
                "{msg}\nTotal amount due (including this document): {total_credit_formatted}"
            ))))
        } else {
            Ok(Ret::Value(Value::from(format!(
                "{msg}\nTotal amount due: {total_credit_formatted}"
            ))))
        }
    }
}

method! {
    /// `_compute_quick_edit_mode(self)` (account_move.py:2177),
    /// `@api.depends('journal_id.type', 'company_id')`.
    pub async fn _compute_quick_edit_mode(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let move_with_quick_edit_enabled =
            recs.filtered_field("company_id.quick_edit_mode_enabled").await?;
        (recs.difference(&move_with_quick_edit_enabled)?)
            .set("quick_edit_mode", Value::Bool(false))
            .await?;
        for mv in move_with_quick_edit_enabled.iter() {
            let quick_edit_mode = mv.recs("company_id").await?.get("quick_edit_mode").await?.to_string();
            let journal_type = mv.recs("journal_id").await?.get("type").await?.to_string();
            let enabled = if journal_type == "sale" {
                quick_edit_mode == "out_invoices" || quick_edit_mode == "out_and_in_invoices"
            } else if journal_type == "purchase" {
                quick_edit_mode == "in_invoices" || quick_edit_mode == "out_and_in_invoices"
            } else {
                false
            };
            mv.set("quick_edit_mode", Value::from(enabled)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_quick_encoding_vals(self)` (account_move.py:2190),
    /// `@api.depends('quick_edit_total_amount', 'invoice_line_ids.price_total', 'tax_totals')`.
    pub async fn _compute_quick_encoding_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for mv in recs.iter() {
            let suggestions = call_value(
                mv.call("_get_quick_edit_suggestions", &[], &Object::new()).await?,
            );
            mv.set("quick_encoding_vals", suggestions).await?;
        }
        Ok(Ret::None)
    }
}
