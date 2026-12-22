//! Port of the defaults and the compute methods of `AccountPaymentTerm`
//! (`odoo/addons/account/models/account_payment_term.py` lines 15-19 and
//! 46-132).

use odoo::prelude::*;
use odoo_orm::fields_temporal::date_context_today;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::{
    f64_of, format_lang_with_currency, id_or_false, into_value, rec_ids_value, ret_value,
};

method! {
    /// `_default_line_ids(self)` (account_payment_term.py:15): one 100%
    /// percent line due immediately (`[Command.create({...})]`).
    pub async fn _default_line_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let command = Value::from_vec(vec![
            Value::Int(Command::Create.code()),
            v!(0),
            v!({"value": "percent", "value_amount": 100.0, "nb_days": 0}),
        ]);
        Ok(Ret::Value(Value::from_vec(vec![command])))
    }
}

method! {
    /// `_default_example_date(self)` (account_payment_term.py:18):
    /// `self.env.context.get('example_date') or fields.Date.context_today(self)`.
    pub async fn _default_example_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let example_date = recs.env().context().get("example_date").cloned();
        let example_date = match example_date {
            Some(value) if value.is_truthy() => value,
            _ => Value::from(date_context_today(recs, None).await?),
        };
        Ok(Ret::Value(example_date))
    }
}

method! {
    /// `_compute_fiscal_country_codes(self)` (account_payment_term.py:48),
    /// `@api.depends('company_id') @api.depends_context('allowed_company_ids')`.
    pub async fn _compute_fiscal_country_codes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let company = record.recs("company_id").await?;
            // `record.company_id or self.env.companies`
            let allowed_companies = if company.is_empty() {
                recs.env().companies().await?
            } else {
                company
            };
            let codes = allowed_companies.mapped("account_fiscal_country_id.code").await?;
            let joined = codes.iter().map(Value::to_string).collect::<Vec<_>>().join(",");
            record.set("fiscal_country_codes", Value::from(joined)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_currency_id(self)` (account_payment_term.py:55),
    /// `@api.depends_context('company') @api.depends('company_id')`.
    pub async fn _compute_currency_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for payment_term in recs.iter() {
            let company = payment_term.recs("company_id").await?;
            // `payment_term.company_id.currency_id or self.env.company.currency_id`
            let currency = if company.is_empty() {
                recs.env().company().await?.recs("currency_id").await?
            } else {
                company.recs("currency_id").await?
            };
            payment_term.set("currency_id", id_or_false(&currency)?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_sql_currency_id(self, table)` (account_payment_term.py:59):
    /// `SQL("COALESCE(%s, %s)", table.company_id.currency_id,
    /// self.env.company.currency_id.id)` — the SQL term computing
    /// `currency_id` in database (Python:
    /// `compute_sql='_compute_sql_currency_id'`; the port's `FieldDef` has no
    /// `compute_sql` slot yet — see the status file).
    pub async fn _compute_sql_currency_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let table: String = p.get("table", String::new())?;
        p.done()?;
        let _ = (recs, table);
        todo!("TODO(port): account_payment_term.py:60 uses table.company_id.currency_id field-path SQL (unit orm-search _field_to_sql)")
    }
}

method! {
    /// `_compute_discount_computation(self)` (account_payment_term.py:80),
    /// `@api.depends('company_id')`: the tax-reduction mode of the early
    /// payment discount, from the country of the company.
    pub async fn _compute_discount_computation(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for pay_term in recs.iter() {
            let company = pay_term.recs("company_id").await?;
            // `pay_term.company_id.country_code or self.env.company.country_code`
            let mut country_code = if company.is_empty() {
                Value::Bool(false)
            } else {
                company.get("country_code").await?
            };
            if !country_code.is_truthy() {
                country_code = recs.env().company().await?.get("country_code").await?;
            }
            let value = if country_code == v!("BE") {
                "mixed"
            } else if country_code == v!("NL") {
                "excluded"
            } else {
                "included"
            };
            pay_term.set("early_pay_discount_computation", v!(value)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_example_invalid(self)` (account_payment_term.py:91),
    /// `@api.depends('line_ids')`: the example is invalid without any line.
    pub async fn _compute_example_invalid(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for payment_term in recs.iter() {
            let line_ids = payment_term.recs("line_ids").await?;
            payment_term.set("example_invalid", Value::Bool(line_ids.is_empty())).await?;
        }
        Ok(Ret::None)
    }
}

/// `record.example_date or fields.Date.context_today(record)`.
async fn example_date_ref(record: &Records, example_date: &Value) -> OdooResult<Value> {
    if example_date.is_truthy() {
        Ok(example_date.clone())
    } else {
        Ok(Value::from(date_context_today(record, None).await?))
    }
}

method! {
    /// `_compute_example_preview(self)` (account_payment_term.py:96),
    /// `@api.depends('currency_id', 'example_amount', 'example_date',
    /// 'line_ids.value', 'line_ids.value_amount', 'line_ids.nb_days',
    /// 'early_discount', 'discount_percentage', 'discount_days')`: the HTML
    /// preview of the installments and of the early payment discount.
    pub async fn _compute_example_preview(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let mut example_preview = String::new();
            record.set("example_preview_discount", v!("")).await?;
            let currency = record.recs("currency_id").await?;
            let example_date = record.get("example_date").await?;
            let example_amount = record.get("example_amount").await?;
            let early_discount = record.get("early_discount").await?.is_truthy();
            if early_discount {
                let date_ref = example_date_ref(&record, &example_date).await?;
                let date = into_value(
                    record
                        .call("_get_last_discount_date_formatted", &[date_ref], &Object::new())
                        .await?,
                );
                let discount_amount = ret_value(
                    record
                        .call(
                            "_get_amount_due_after_discount",
                            &[example_amount.clone(), v!(0.0)],
                            &Object::new(),
                        )
                        .await?,
                    "account.payment.term._get_amount_due_after_discount",
                )?;
                let amount = format_lang_with_currency(
                    &record,
                    f64_of(&discount_amount, "the discount amount")?,
                    &currency,
                )
                .await?;
                record
                    .set(
                        "example_preview_discount",
                        format!("Early Payment Discount: <b>{amount}</b> if paid before <b>{date}</b>"),
                    )
                    .await?;
            }

            let example_invalid = record.get("example_invalid").await?.is_truthy();
            if !example_invalid {
                let date_ref = example_date_ref(&record, &example_date).await?;
                let company = recs.env().company().await?;
                let terms = ret_value(
                    record
                        .call(
                            "_compute_terms",
                            &[],
                            &vals! {
                                "date_ref": date_ref,
                                "currency": rec_ids_value(&currency)?,
                                "company": rec_ids_value(&company)?,
                                "tax_amount": 0,
                                "tax_amount_currency": 0,
                                "untaxed_amount": example_amount.clone(),
                                "untaxed_amount_currency": example_amount,
                                "sign": 1,
                            },
                        )
                        .await?,
                    "account.payment.term._compute_terms",
                )?;
                let amount_by_date = super::ret_object(
                    record.call("_get_amount_by_date", &[terms], &Object::new()).await?,
                    "account.payment.term._get_amount_by_date",
                )?;
                for (index, (_key, info_by_dates)) in amount_by_date.iter().enumerate() {
                    let date = info_by_dates
                        .get("date")
                        .map(Value::to_string)
                        .ok_or_else(|| OdooError::internal("KeyError: 'date'"))?;
                    let amount = info_by_dates
                        .get("amount")
                        .and_then(Value::to_f64)
                        .ok_or_else(|| OdooError::internal("KeyError: 'amount'"))?;
                    let count = index + 1;
                    let formatted =
                        format_lang_with_currency(&record, amount, &currency).await?;
                    // example_preview += "<div>" + _("...") + "</div>"
                    example_preview += &format!(
                        "<div><b>{count}</b> - Installment of <b>{formatted}</b> due on \
                         <b style='color: #704A66;'>{date}</b></div>"
                    );
                }
            }

            record.set("example_preview", example_preview).await?;
        }
        Ok(Ret::None)
    }
}
