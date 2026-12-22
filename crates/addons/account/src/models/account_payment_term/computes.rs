//! Port of the defaults and the compute methods of `AccountPaymentTerm`
//! (`odoo/addons/account/models/account_payment_term.py` lines 15-19 and
//! 46-132).

use odoo::prelude::*;
use odoo_orm::fields_temporal::date_context_today;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_orm::query::TableSQL;
use odoo_tools::sql::{SqlArg, SQL};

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
    /// `currency_id` in database (the `compute_sql` hook of the field; the
    /// table travels as a token).
    pub async fn _compute_sql_currency_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let table_value: Value = p.get("table", Value::Null)?;
        p.done()?;
        let table = TableSQL::from_token(&table_value)?;
        // Python: `table.company_id.currency_id` — the company table is joined
        let company_currency = table.get_path_sql("company_id.currency_id").await?;
        // Python: `self.env.company.currency_id.id`
        let currency = recs.env().company().await?.recs("currency_id").await?;
        let currency_id = match currency.ids() {
            [id] => id.as_i64().unwrap_or_default(),
            _ => 0,
        };
        let (sql, params) = SQL::format(
            "COALESCE(%s, %s)",
            [SqlArg::Sql(company_currency), SqlArg::Value(Value::Int(currency_id))],
        )?
        .sql_tuple();
        Ok(Ret::Value(v!([sql, v!(params)])))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::environments::Environment;
    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
    use odoo_orm::query::Query;
    use odoo_orm::registry::Registry;

    fn defined(model: &str, mut field: odoo_orm::fields::FieldDef) -> odoo_orm::fields::FieldDef {
        let name = field.name.clone();
        field.setup_attrs(model, &name);
        field
    }

    #[tokio::test]
    async fn test_compute_sql_currency_id() {
        // res.currency(id), res.company(id, currency_id), account.payment.term(id, company_id, currency_id)
        let mut registry = Registry::init("payment_term_sql", Vec::new());
        let mut currency = ModelClass::new("res.currency", ModelMeta::new("res.currency"));
        currency.fields.insert("id".into(), odoo_orm::fields::FieldDef::id());
        registry.set_model("res.currency", std::sync::Arc::new(currency));
        let mut company = ModelClass::new("res.company", ModelMeta::new("res.company"));
        company.fields.insert("id".into(), odoo_orm::fields::FieldDef::id());
        company.fields.insert("currency_id".into(), defined("res.company", FieldDef::many2one("currency_id", "res.currency")));
        registry.set_model("res.company", std::sync::Arc::new(company));
        let mut term = ModelClass::new("account.payment.term", ModelMeta::new("account.payment.term"));
        term.fields.insert("id".into(), odoo_orm::fields::FieldDef::id());
        term.fields.insert("company_id".into(), defined("account.payment.term", FieldDef::many2one("company_id", "res.company")));
        let currency_id = FieldDef::many2one("currency_id", "res.currency")
            .compute("_compute_currency_id")
            .compute_sudo(true)
            .compute_sql("_compute_sql_currency_id");
        term.fields.insert("currency_id".into(), defined("account.payment.term", currency_id));
        term.methods.insert(
            "_compute_sql_currency_id".into(),
            std::sync::Arc::new(MethodChain::from_methods(vec![odoo_orm::method::Method::new(
                "_compute_sql_currency_id",
                _compute_sql_currency_id,
            )])),
        );
        registry.set_model("account.payment.term", std::sync::Arc::new(term));

        let env = Environment::detached(std::sync::Arc::new(registry));
        // the current company (context) uses currency 5
        let company = env.model("res.company").browse(vec![1_i64]);
        let field = company.class().get_field("currency_id").unwrap().clone();
        env.cache().set(&company, &field, v!(5), false).await.unwrap();
        let recs = env.model("account.payment.term").with_context(vals! {"allowed_company_ids": v!([1])});

        let query = Query::new(Some(&recs), None, None).unwrap();
        let currency_id = recs.class().get_field("currency_id").unwrap();
        let sql = odoo_orm::models_search::field_sql::field_to_sql(currency_id, &query.table()).await.unwrap();
        let (text, params) = sql.sql_tuple();
        let company_alias = odoo_orm::query::_generate_table_alias(query.table().alias(), "company_id");
        assert_eq!(text, format!("COALESCE(\"{company_alias}\".\"currency_id\", %s)"));
        assert_eq!(params, vec![v!(5)]);
        let from = query.from_clause().unwrap().sql_tuple().0;
        assert!(from.contains("LEFT JOIN") && from.contains("res_company"), "{from}");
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
