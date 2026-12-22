//! The invoice computes of `AccountMove`
//! (`odoo/addons/account/models/account_move.py` lines 1055-1203): the
//! always-tax-exigible flag, the partner / fiscal position / bank chain, the
//! payment terms, the delivery and taxable-supply dates and the currency
//! fields.

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::fields_temporal::date_context_today;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::compute_sequence::{is_purchase_document, is_sale_document};
use super::helpers::{call_recs, call_value, rec_ids_value};

method! {
    /// `_search_secured(self, operator, value)` (account_move.py:1055).
    pub async fn _search_secured(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", "=".to_string())?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        // Python: `if operator != 'in': return NotImplemented` — the caller
        // surfaces NotImplemented as an internal error (see the status file)
        if operator != "in" {
            return Err(OdooError::internal("NotImplemented"));
        }
        // `assert list(value) == [True]`
        let is_true = value.as_slice().map(|items| {
            items.len() == 1 && items[0].py_eq(&Value::Bool(true))
        });
        if is_true != Some(true) {
            return Err(OdooError::internal("assert list(value) == [True]"));
        }
        let _ = recs;
        Ok(Ret::Value(v!([v!(["inalterable_hash", "!=", false])])))
    }
}

method! {
    /// `_compute_always_tax_exigible(self)` (account_move.py:1062),
    /// `@api.depends('line_ids.account_id.account_type')`.
    pub async fn _compute_always_tax_exigible(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let without_prefetch = recs.with_context(vals! {"prefetch_fields": false});
        for record in without_prefetch.iter() {
            // We need to check is_invoice as well because always_tax_exigible is used to
            // set the tags as well, during the encoding. So, if no receivable/payable
            // line has been created yet, the invoice would be detected as always exigible,
            // and set the tags on some lines ; which would be wrong.
            let journal_type = record.recs("journal_id").await?.get("type").await?;
            let is_bank_or_cash = journal_type == v!("bank") || journal_type == v!("cash");
            let is_invoice = call_value(
                record.call("is_invoice", &[v!(true)], &Object::new()).await?,
            );
            let tax_cash_basis_values = call_value(
                record
                    .call("_collect_tax_cash_basis_values", &[], &Object::new())
                    .await?,
            );
            let always_tax_exigible = is_bank_or_cash
                || (!is_invoice.is_truthy() && !tax_cash_basis_values.is_truthy());
            record.set("always_tax_exigible", Value::Bool(always_tax_exigible)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_commercial_partner_id(self)` (account_move.py:1072),
    /// `@api.depends('partner_id')`.
    pub async fn _compute_commercial_partner_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for mv in recs.iter() {
            let commercial_partner = mv.recs("partner_id").await?.recs("commercial_partner_id").await?;
            mv.set("commercial_partner_id", rec_ids_value(&commercial_partner)?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_partner_shipping_id(self)` (account_move.py:1077),
    /// `@api.depends('partner_id')`.
    pub async fn _compute_partner_shipping_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for mv in recs.iter() {
            if call_value(mv.call("is_invoice", &[v!(true)], &Object::new()).await?).is_truthy() {
                // `addr = move.partner_id.address_get(['delivery'])`
                let addr = call_value(
                    mv.recs("partner_id")
                        .await?
                        .call("address_get", &[v!(["delivery"])], &Object::new())
                        .await?,
                );
                let delivery = addr.get("delivery").cloned().unwrap_or(Value::Bool(false));
                // `move.partner_shipping_id = addr and addr.get('delivery')`
                let value = if addr.is_truthy() { delivery } else { Value::Bool(false) };
                mv.set("partner_shipping_id", value).await?;
            } else {
                mv.set("partner_shipping_id", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_fiscal_position_id(self)` (account_move.py:1086),
    /// `@api.depends('partner_id', 'partner_shipping_id', 'company_id',
    /// 'move_type')`.
    pub async fn _compute_fiscal_position_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for mv in recs.iter() {
            let move_type = mv.get("move_type").await?.to_string();
            let receipt_fiscal_position = match move_type.as_str() {
                "in_receipt" => Some(
                    mv.recs("company_id")
                        .await?
                        .get("account_purchase_receipt_fiscal_position_id")
                        .await?,
                ),
                _ => None,
            };
            if let Some(receipt_fiscal_position) =
                receipt_fiscal_position.filter(|value| value.is_truthy())
            {
                mv.set("fiscal_position_id", receipt_fiscal_position).await?;
                continue;
            }
            // `delivery_partner = self.env['res.partner'].browse(
            //      move.partner_shipping_id.id
            //      or move.partner_id.address_get(['delivery'])['delivery'])`
            let partner_shipping_id = mv.recs("partner_shipping_id").await?.get("id").await?;
            let delivery_id = if partner_shipping_id.is_truthy() {
                partner_shipping_id
            } else {
                let addr = call_value(
                    mv.recs("partner_id")
                        .await?
                        .call("address_get", &[v!(["delivery"])], &Object::new())
                        .await?,
                );
                addr.get("delivery").cloned().unwrap_or(Value::Bool(false))
            };
            let delivery_partner = recs.model("res.partner").browse(match delivery_id.as_i64() {
                Some(id) => vec![Id::Db(id)],
                None => vec![],
            });
            // `self.env['account.fiscal.position'].with_company(move.company_id)
            //      ._get_fiscal_position(move.partner_id, delivery=delivery_partner)`
            let company = mv.recs("company_id").await?;
            let fiscal_position_model = recs.model("account.fiscal.position").with_company(&company).await?;
            let partner = mv.recs("partner_id").await?;
            let fiscal_position = call_recs(
                fiscal_position_model
                    .call(
                        "_get_fiscal_position",
                        &[rec_ids_value(&partner)?],
                        &vals! {"delivery": rec_ids_value(&delivery_partner)?},
                    )
                    .await?,
                &fiscal_position_model,
            );
            mv.set("fiscal_position_id", rec_ids_value(&fiscal_position)?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_partner_bank_id(self)` (account_move.py:1102),
    /// `@api.depends('bank_partner_id', 'currency_id',
    /// 'preferred_payment_method_line_id')`.
    pub async fn _compute_partner_bank_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for mv in recs.iter() {
            let is_inbound = call_value(mv.call("is_inbound", &[], &Object::new()).await?);
            // `payment_method := (move.preferred_payment_method_line_id
            //      or move.bank_partner_id.property_inbound_payment_method_line_id)`
            let preferred = mv.recs("preferred_payment_method_line_id").await?;
            let payment_method = if !preferred.is_empty() {
                preferred
            } else {
                mv.recs("bank_partner_id")
                    .await?
                    .recs("property_inbound_payment_method_line_id")
                    .await?
            };
            let payment_method_journal = payment_method.recs("journal_id").await?;
            if is_inbound.is_truthy() && !payment_method.is_empty() && !payment_method_journal.is_empty() {
                let bank_account = payment_method_journal.recs("bank_account_id").await?;
                mv.set("partner_bank_id", rec_ids_value(&bank_account)?).await?;
                continue;
            }

            let bank_partner = mv.recs("bank_partner_id").await?;
            let company = mv.recs("company_id").await?;
            let company_domain = match recs
                .model("res.partner.bank")
                .call("_check_company_domain", &[rec_ids_value(&company)?], &Object::new())
                .await?
            {
                Ret::Value(domain) => domain.as_slice().map(<[Value]>::to_vec).unwrap_or_default(),
                _ => Vec::new(),
            };
            let mut domain = company_domain;
            // ('active', '=', True): active_test could be False in the context
            domain.push(v!(["active", "=", true]));
            let bank_ids = bank_partner.recs("bank_ids").await?;
            let candidates = bank_ids.filtered_domain(&Domain::new(&Value::from_vec(domain))?).await?;
            // `.sorted(lambda b: not b.allow_out_payment)[:1]` — Python sorts
            // by the boolean (False first); the port maps it to 0/1 for the
            // value comparator
            let sorted = candidates
                .sorted_by(
                    |b| async move {
                        let allow_out_payment = b.get("allow_out_payment").await?;
                        Ok(Value::Int(i64::from(!allow_out_payment.is_truthy())))
                    },
                    false,
                )
                .await?;
            let partner_bank = sorted.slice(0, Some(1));
            mv.set("partner_bank_id", rec_ids_value(&partner_bank)?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_invoice_payment_term_id(self)` (account_move.py:1119),
    /// `@api.depends('partner_id')`.
    pub async fn _compute_invoice_payment_term_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for mv in recs.iter() {
            let company = mv.recs("company_id").await?;
            let mv = mv.with_company(&company).await?;
            let current = mv.get("invoice_payment_term_id").await?;
            if is_sale_document(&mv, true).await? {
                let partner_term = mv.recs("partner_id").await?.get("property_payment_term_id").await?;
                let value = if partner_term.is_truthy() { partner_term } else { current };
                mv.set("invoice_payment_term_id", value).await?;
            } else if is_purchase_document(&mv, true).await? {
                let partner_term = mv
                    .recs("partner_id")
                    .await?
                    .get("property_supplier_payment_term_id")
                    .await?;
                let value = if partner_term.is_truthy() { partner_term } else { current };
                mv.set("invoice_payment_term_id", value).await?;
            } else {
                mv.set("invoice_payment_term_id", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_invoice_date_due(self)` (account_move.py:1130),
    /// `@api.depends('needed_terms')`.
    pub async fn _compute_invoice_date_due(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for mv in recs.iter() {
            // `needed_terms = move.needed_terms or ()` — the JSON value is the
            // `list(needed_terms.items())` of `_compute_needed_terms`
            let needed_terms = mv.get("needed_terms").await?;
            // `max((k['date_maturity'] for k, _ in needed_terms if k), default=False)`
            let mut due_date = Value::Bool(false);
            for item in needed_terms.as_slice().unwrap_or_default() {
                let Some(pair) = item.as_slice() else { continue };
                let key = pair.first().cloned().unwrap_or(Value::Bool(false));
                if !key.is_truthy() {
                    continue;
                }
                let date_maturity = key.get("date_maturity").cloned().unwrap_or(Value::Bool(false));
                if !date_maturity.is_truthy() {
                    continue;
                }
                if !due_date.is_truthy() || date_maturity.py_cmp(&due_date) == Some(std::cmp::Ordering::Greater) {
                    due_date = date_maturity;
                }
            }
            let current_due = mv.get("invoice_date_due").await?;
            let invoice_date = mv.get("invoice_date").await?;
            let value = if due_date.is_truthy() {
                due_date
            } else if current_due.is_truthy() {
                current_due
            } else {
                invoice_date
            };
            mv.set("invoice_date_due", value).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_delivery_date(self)` (account_move.py:1136) — the Python
    /// body is `pass`.
    pub async fn _compute_delivery_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_show_delivery_date(self)` (account_move.py:1140),
    /// `@api.depends('delivery_date')`.
    pub async fn _compute_show_delivery_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for mv in recs.iter() {
            let delivery_date = mv.get("delivery_date").await?;
            // `move.delivery_date and move.is_sale_document()`
            let is_sale = is_sale_document(&mv, false).await?;
            mv.set("show_delivery_date", Value::Bool(delivery_date.is_truthy() && is_sale)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_taxable_supply_date(self)` (account_move.py:1144) — the
    /// Python body is `pass`.
    pub async fn _compute_taxable_supply_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_show_taxable_supply_date(self)` (account_move.py:1147).
    pub async fn _compute_show_taxable_supply_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for mv in recs.iter() {
            mv.set("show_taxable_supply_date", Value::Bool(false)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_taxable_supply_date_placeholder(self)` (account_move.py:1151).
    pub async fn _compute_taxable_supply_date_placeholder(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for mv in recs.iter() {
            mv.set("taxable_supply_date_placeholder", "").await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_currency_id(self)` (account_move.py:1156),
    /// `@api.depends('journal_id', 'statement_line_id')`.
    pub async fn _compute_currency_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for invoice in recs.iter() {
            // `statement_line_id.foreign_currency_id or journal_id.currency_id
            //  or currency_id or journal_id.company_id.currency_id`
            let statement_currency = invoice.recs("statement_line_id").await?.recs("foreign_currency_id").await?;
            let journal_currency = invoice.recs("journal_id").await?.recs("currency_id").await?;
            let current = invoice.recs("currency_id").await?;
            let currency = if !statement_currency.is_empty() {
                statement_currency
            } else if !journal_currency.is_empty() {
                journal_currency
            } else if !current.is_empty() {
                current
            } else {
                invoice
                    .recs("journal_id")
                    .await?
                    .recs("company_id")
                    .await?
                    .recs("currency_id")
                    .await?
            };
            invoice.set("currency_id", rec_ids_value(&currency)?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_invoice_currency_rate_date(self)` (account_move.py:1166).
    pub async fn _get_invoice_currency_rate_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let invoice_date = recs.get("invoice_date").await?;
        let date = if invoice_date.is_truthy() {
            invoice_date
        } else {
            Value::from(date_context_today(recs, None).await?)
        };
        Ok(Ret::Value(date))
    }
}

method! {
    /// `_get_default_currency_rate_date(self)` (account_move.py:1170).
    pub async fn _get_default_currency_rate_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let invoice_date = recs.get("invoice_date").await?;
        let date = if invoice_date.is_truthy() {
            invoice_date
        } else {
            // `self.create_date.date()`
            match recs.get("create_date").await?.as_datetime() {
                Some(create_date) => Value::from(create_date.date()),
                None => Value::Bool(false),
            }
        };
        Ok(Ret::Value(date))
    }
}

method! {
    /// `_get_expected_currency_rate_at(self, date)` (account_move.py:1174).
    pub async fn _get_expected_currency_rate_at(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let date: Value = p.get("date", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        // `self.env['res.currency']._get_conversion_rate(
        //      from_currency=self.company_currency_id, to_currency=self.currency_id,
        //      company=self.company_id, date=date)`
        let from_currency = recs.recs("company_currency_id").await?;
        let to_currency = recs.recs("currency_id").await?;
        let company = recs.recs("company_id").await?;
        let rate = call_value(
            recs.model("res.currency")
                .call(
                    "_get_conversion_rate",
                    &[],
                    &vals! {
                        "from_currency": rec_ids_value(&from_currency)?,
                        "to_currency": rec_ids_value(&to_currency)?,
                        "company": rec_ids_value(&company)?,
                        "date": date,
                    },
                )
                .await?,
        );
        Ok(Ret::Value(rate))
    }
}

method! {
    /// `_compute_expected_currency_rate(self)` (account_move.py:1184),
    /// `@api.depends('currency_id', 'company_currency_id', 'company_id',
    /// 'invoice_date', 'taxable_supply_date')`.
    pub async fn _compute_expected_currency_rate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for mv in recs.iter() {
            let currency = mv.recs("currency_id").await?;
            if !currency.is_empty() {
                let rate_date = call_value(
                    mv.call("_get_invoice_currency_rate_date", &[], &Object::new()).await?,
                );
                let rate = call_value(
                    mv.call("_get_expected_currency_rate_at", &[rate_date], &Object::new()).await?,
                );
                mv.set("expected_currency_rate", rate).await?;
            } else {
                mv.set("expected_currency_rate", v!(1)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_invoice_currency_rate(self)` (account_move.py:1192),
    /// `@api.depends('currency_id', 'company_currency_id', 'company_id',
    /// 'invoice_date', 'taxable_supply_date')`.
    pub async fn _compute_invoice_currency_rate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for mv in recs.iter() {
            if call_value(mv.call("is_invoice", &[v!(true)], &Object::new()).await?).is_truthy() {
                let expected = mv.get("expected_currency_rate").await?;
                mv.set("invoice_currency_rate", expected).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_direction_sign(self)` (account_move.py:1198),
    /// `@api.depends('move_type')`.
    pub async fn _compute_direction_sign(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for invoice in recs.iter() {
            let move_type = invoice.get("move_type").await?;
            let is_outbound = call_value(invoice.call("is_outbound", &[], &Object::new()).await?);
            let sign = if move_type == v!("entry") || is_outbound.is_truthy() { 1 } else { -1 };
            invoice.set("direction_sign", Value::Int(sign)).await?;
        }
        Ok(Ret::None)
    }
}
