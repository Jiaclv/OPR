//! Port of the compute methods of the `ResPartner` accounting extension
//! (`odoo/addons/account/models/partner.py`): the fiscal-country codes, the
//! credit / debit pair and the receivable searches, the invoiced totals, the
//! days-sales-outstanding, the company currency (value and SQL), the counts
//! and the EDI-format pair.

use odoo::prelude::*;
use odoo_orm::fields_temporal::date_context_today;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_orm::query::Query;
use odoo_tools::sql::{SqlArg, SQL};

use super::{db_id, f64_of, i64_of, id_or_false, ids_of_value, ids_value_list, rec_ids_value, recs_of_value, ret_value};

method! {
    /// `_compute_fiscal_country_codes(self)` (partner.py:373),
    /// `@api.depends('company_id', 'country_code')`
    /// `@api.depends_context('allowed_company_ids')`.
    pub async fn _compute_fiscal_country_codes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let company = record.recs("company_id").await?;
            // allowed_companies = record.company_id or self.env.companies
            let allowed_companies = if company.is_empty() {
                recs.env().companies().await?
            } else {
                company
            };
            // country_codes = allowed_companies.mapped('account_fiscal_country_id.code')
            let mut country_codes: Vec<String> = Vec::new();
            for code in allowed_companies.mapped("account_fiscal_country_id.code").await? {
                let code = code.to_string();
                if !country_codes.contains(&code) {
                    country_codes.push(code);
                }
            }
            let country_code = record.get("country_code").await?;
            if country_code.is_truthy() {
                let code = country_code.to_string();
                if !country_codes.contains(&code) {
                    country_codes.push(code);
                }
            }
            // record.fiscal_country_codes = ",".join(set(country_codes))
            record.set("fiscal_country_codes", Value::from(country_codes.join(","))).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_fiscal_country_group_codes(self)` (partner.py:383),
    /// `@api.depends('company_id')` `@api.depends_context('allowed_company_ids')`.
    pub async fn _compute_fiscal_country_group_codes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for partner in recs.iter() {
            let company = partner.recs("company_id").await?;
            let allowed_companies = if company.is_empty() {
                recs.env().companies().await?
            } else {
                company
            };
            // partner.fiscal_country_group_codes = list({
            //     code for company in allowed_companies
            //     for code in company.account_fiscal_country_group_codes
            // })
            let mut codes: Vec<Value> = Vec::new();
            for company in allowed_companies.iter() {
                for code in company.get("account_fiscal_country_group_codes").await?.as_slice().unwrap_or_default() {
                    if !codes.contains(code) {
                        codes.push(code.clone());
                    }
                }
            }
            partner.set("fiscal_country_group_codes", Value::from_vec(codes)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_credit_debit_get(self)` (partner.py:402), `@api.depends_context('company')`:
    /// the total receivable / payable of every partner, from the posted move
    /// lines on the receivable / payable accounts.
    pub async fn _credit_debit_get(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        if recs.is_empty() {
            recs.set("debit", Value::Bool(false)).await?;
            recs.set("credit", Value::Bool(false)).await?;
            return Ok(Ret::None);
        }
        let company = recs.env().company().await?;
        let root_id = company.recs("root_id").await?;
        // query = self.env['account.move.line']._search([...], bypass_access=True)
        let mut search_kwargs = Object::new();
        search_kwargs.insert("bypass_access".into(), v!(true));
        let domain = v!([
            v!(["parent_state", "=", "posted"]),
            v!(["company_id", "child_of", id_or_false(&root_id)?]),
        ]);
        let query_token = ret_value(
            recs.model("account.move.line").call("_search", &[domain], &search_kwargs).await?,
            "account.move.line._search",
        )?;
        let query = Query::from_token(&query_token)
            .ok_or_else(|| OdooError::internal("account.move.line._search did not return a query token"))?;
        recs
            .model("account.move.line")
            .flush_model(Some(&["account_id", "amount_residual", "company_id", "parent_state", "partner_id", "reconciled"]))
            .await?;
        recs.model("account.account").flush_model(Some(&["account_type"])).await?;
        let ids: Vec<Value> = ids_value_list(recs)?;
        let where_clause = query.where_clause()?;
        let where_clause = if where_clause.is_truthy() { where_clause } else { SQL::new("TRUE")? };
        let sql = SQL::format(
            r#"
            SELECT account_move_line.partner_id, a.account_type, SUM(account_move_line.amount_residual)
            FROM %s
            LEFT JOIN account_account a ON (account_move_line.account_id=a.id)
            WHERE a.account_type IN ('asset_receivable','liability_payable')
            AND account_move_line.partner_id IN %s
            AND account_move_line.reconciled IS NOT TRUE
            AND %s
            GROUP BY account_move_line.partner_id, a.account_type
            "#,
            [
                SqlArg::Sql(query.from_clause()?),
                SqlArg::Value(Value::Tuple(ids)),
                SqlArg::Sql(where_clause),
            ],
        )?;
        let mut treated_ids: Vec<Id> = Vec::new();
        for row in recs.env().execute_query(&sql).await? {
            let pid = row.first().cloned().unwrap_or(Value::Bool(false));
            let account_type = row.get(1).cloned().unwrap_or(Value::Bool(false));
            let val = row.get(2).cloned().unwrap_or(Value::Bool(false));
            let partner = recs.browse(ids_of_value(&pid));
            // `if partner not in treated`
            let already_treated = !partner.is_empty() && treated_ids.contains(partner.ids().first().unwrap_or(&Id::Db(0)));
            if account_type.as_str() == Some("asset_receivable") {
                partner.set("credit", val).await?;
                if !already_treated {
                    partner.set("debit", Value::Bool(false)).await?;
                    treated_ids.push(partner.id()?);
                }
            } else if account_type.as_str() == Some("liability_payable") {
                // partner.debit = -val
                partner.set("debit", Value::from(-f64_of(&val, "the move line residual")?)).await?;
                if !already_treated {
                    partner.set("credit", Value::Bool(false)).await?;
                    treated_ids.push(partner.id()?);
                }
            }
        }
        let treated = recs.browse(treated_ids);
        // remaining = (self - treated); remaining.debit = False; remaining.credit = False
        let remaining = recs.difference(&treated)?;
        remaining.set("debit", Value::Bool(false)).await?;
        remaining.set("credit", Value::Bool(false)).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_credit_to_invoice(self)` (partner.py:447),
    /// `@api.depends_context('company')`: to be overridden in Sales.
    pub async fn _compute_credit_to_invoice(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.set("credit_to_invoice", Value::Bool(false)).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_asset_difference_search(self, account_type, operator, operand)`
    /// (partner.py:451): the domain of the partners whose residual on the
    /// accounts of `account_type` matches the comparison.
    pub async fn _asset_difference_search(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let account_type: String = p.get("account_type", String::new())?;
        let operator: String = p.get("operator", String::new())?;
        let operand: Value = p.get("operand", Value::Null)?;
        p.done()?;
        let Some(operator_sql) = super::sql_operator(&operator) else {
            return Ok(Ret::Value(v!([])));
        };
        if !operand.is_number() {
            return Ok(Ret::Value(v!([])));
        }
        let mut sign: i64 = 1;
        if account_type == "liability_payable" {
            sign = -1;
        }
        let root_id = recs.env().company().await?.recs("root_id").await?;
        let sql = SQL::format(
            r#"
            SELECT aml.partner_id
              FROM res_partner partner
         LEFT JOIN account_move_line aml ON aml.partner_id = partner.id
              JOIN account_move move ON move.id = aml.move_id
              JOIN res_company line_company ON line_company.id = aml.company_id
        RIGHT JOIN account_account acc ON aml.account_id = acc.id
             WHERE acc.account_type = %s
               AND acc.active
               AND SPLIT_PART(line_company.parent_path, '/', 1)::int = %s
               AND move.state = 'posted'
          GROUP BY aml.partner_id
            HAVING %s * COALESCE(SUM(aml.amount_residual), 0) %s %s"#,
            [
                SqlArg::Value(Value::from(account_type)),
                SqlArg::Value(id_or_false(&root_id)?),
                SqlArg::Value(Value::Int(sign)),
                SqlArg::Sql(operator_sql),
                SqlArg::Value(operand),
            ],
        )?;
        let res = recs.env().execute_query(&sql).await?;
        // [('id', 'in', [r[0] for r in res])]
        let ids: Vec<Value> = res
            .iter()
            .map(|row| row.first().cloned().unwrap_or(Value::Bool(false)))
            .collect();
        Ok(Ret::Value(v!([v!(["id", "in", Value::from_vec(ids)])])))
    }
}

method! {
    /// `_credit_search(self, operator, operand)` (partner.py:478), `@api.model`.
    pub async fn _credit_search(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let operand: Value = p.get("operand", Value::Null)?;
        p.done()?;
        // return self._asset_difference_search('asset_receivable', operator, operand)
        recs.call("_asset_difference_search", &[v!("asset_receivable"), v!(operator), operand], &Object::new()).await
    }
}

method! {
    /// `_debit_search(self, operator, operand)` (partner.py:482), `@api.model`.
    pub async fn _debit_search(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let operand: Value = p.get("operand", Value::Null)?;
        p.done()?;
        // return self._asset_difference_search('liability_payable', operator, operand)
        recs.call("_asset_difference_search", &[v!("liability_payable"), v!(operator), operand], &Object::new()).await
    }
}

method! {
    /// `_invoice_total(self)` (partner.py:485): compute the total amount
    /// invoiced to the partner. Multiple currencies may have been linked to
    /// the invoices, then it is important to define a unique currency to
    /// compute the total amount otherwise this one is meaningless. This
    /// currency is either the one of the partner's company if they have one
    /// or the currency of the environment's company.
    pub async fn _invoice_total(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.set("total_invoiced", Value::from(0.0)).await?;
        if !recs.is_empty() {
            // all_partners = self.with_context(active_test=False).search_fetch(
            //     [('id', 'child_of', self.ids)], ['parent_id'])
            let all_partners = recs
                .with_context(vals! {"active_test": false})
                .search_fetch(&v!([v!(["id", "child_of", Value::from_vec(ids_value_list(recs)?)])]), Some(&["parent_id"]), 0, None, None)
                .await?;
            let company = recs.env().company().await?;
            let companies = recs.env().companies().await?;
            let mut params = Object::new();
            params.insert("partner_ids".into(), Value::Tuple(ids_value_list(&all_partners)?));
            params.insert("company_ids".into(), Value::Tuple(ids_value_list(&companies)?));
            params.insert("default_company_id".into(), id_or_false(&company)?);
            let sql = SQL::format_named(
                r#"SELECT move.partner_id, SUM(move.amount_total_signed * COALESCE(currency_rate.rate, 1))
                     FROM account_move move
                     LEFT JOIN res_partner partner
                       ON partner.id = move.partner_id
                     LEFT JOIN res_company company
                       ON company.id = COALESCE(partner.company_id, %(default_company_id)s)
                     /* To use the exchange rate effective at the creation of the invoice. */
                     LEFT JOIN LATERAL (
                         SELECT rate
                           FROM res_currency_rate
                          WHERE company_id = move.company_id
                            AND currency_id = company.currency_id
                            AND name < move.date
                          ORDER BY name DESC
                          LIMIT 1
                     ) currency_rate
                       ON TRUE
                    WHERE move.state NOT IN ('draft', 'cancel')
                      AND move.company_id IN %(company_ids)s
                      AND move.partner_id IN %(partner_ids)s
                      AND move.move_type IN ('out_invoice', 'out_refund')
                    GROUP BY move.partner_id"#,
                &params,
            )?;
            let all_partner_ids: Vec<String> = all_partners
                .ids()
                .iter()
                .filter_map(|id| id.as_i64().map(|id| id.to_string()))
                .collect();
            for row in recs.env().execute_query(&sql).await? {
                let partner_id_value = row.first().cloned().unwrap_or(Value::Bool(false));
                let total = f64_of(row.get(1).unwrap_or(&Value::Bool(false)), "the invoiced total")?;
                let partner_key = partner_id_value.to_string();
                // Python: `partner = all_partners_by_id[partner_id]` — KeyError on
                // a partner the query returned but search_fetch did not
                if !all_partner_ids.contains(&partner_key) {
                    return Err(OdooError::internal(format!("KeyError: {partner_key}")));
                }
                let mut partner = recs.browse(ids_of_value(&partner_id_value));
                while !partner.is_empty() {
                    if recs.contains(&partner)? {
                        let current = f64_of(&partner.get("total_invoiced").await?, "partner.total_invoiced")?;
                        partner.set("total_invoiced", Value::from(current + total)).await?;
                    }
                    partner = partner.recs("parent_id").await?;
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_days_sales_outstanding(self)` (partner.py:531),
    /// `@api.depends('credit')`.
    pub async fn _compute_days_sales_outstanding(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let company = recs.env().company().await?;
        let commercial_partners = recs.recs("commercial_partner_id").await?;
        let sale_types = ret_value(
            recs.model("account.move")
                .call("get_sale_types", &[v!(true)], &Object::new())
                .await?,
            "account.move.get_sale_types",
        )?;
        let mut group_kwargs = Object::new();
        group_kwargs.insert(
            "domain".into(),
            v!([
                v!(["state", "not in", v!(["draft", "cancel"])]),
                v!(["move_type", "in", sale_types]),
                v!(["company_id", "=", id_or_false(&company)?]),
                v!(["commercial_partner_id", "in", rec_ids_value(&commercial_partners)?]),
            ]),
        );
        group_kwargs.insert("groupby".into(), v!(["commercial_partner_id"]));
        group_kwargs.insert("aggregates".into(), v!(["invoice_date:min", "amount_total_signed:sum"]));
        let groups = ret_value(
            recs.model("account.move").call("_read_group", &[], &group_kwargs).await?,
            "account.move._read_group",
        )?;
        // commercial_partners = {commercial_partner: (invoice_date_min,
        // amount_total_signed_sum) for ...} — the port keys it by the partner id
        let mut commercial_partners_by_id: Vec<(String, Value, Value)> = Vec::new();
        for group in groups.as_slice().unwrap_or_default() {
            let parts = group.as_slice().unwrap_or_default();
            let cp = parts.first().cloned().unwrap_or(Value::Bool(false));
            let date_min = parts.get(1).cloned().unwrap_or(Value::Bool(false));
            let sum = parts.get(2).cloned().unwrap_or(Value::Bool(false));
            commercial_partners_by_id.push((
                ids_of_value(&cp).first().and_then(|id| db_id(id).ok()).map(|id| id.to_string()).unwrap_or_default(),
                date_min,
                sum,
            ));
        }
        let today = date_context_today(recs, None).await?;
        for partner in recs.iter() {
            let key = db_id(&partner.id()?)?.to_string();
            // commercial_partners.get(partner, (fields.Date.context_today(self), 0))
            let (oldest_invoice_date, total_invoiced_tax_included) = commercial_partners_by_id
                .iter()
                .find(|(candidate, _, _)| *candidate == key)
                .map(|(_, date, sum)| (date.clone(), sum.clone()))
                .unwrap_or((Value::from(today), Value::from(0)));
            // days_since_oldest_invoice = (fields.Date.context_today(self) - oldest_invoice_date).days
            let oldest = match oldest_invoice_date {
                Value::Date(date) => date,
                _ => today,
            };
            let days_since_oldest_invoice = (today - oldest).num_days();
            let total = f64_of(&total_invoiced_tax_included, "amount_total_signed:sum")?;
            let value = if total != 0.0 {
                let credit = f64_of(&partner.get("credit").await?, "partner.credit")?;
                (credit / total) * days_since_oldest_invoice as f64
            } else {
                0.0
            };
            partner.set("days_sales_outstanding", Value::from(value)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_available_invoice_template_pdf_report_ids(self)` (partner.py:550).
    pub async fn _compute_available_invoice_template_pdf_report_ids(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret> {
        Params::new(args, kwargs).done()?;
        for partner in recs.iter() {
            let report_ids = ret_value(
                recs.model("account.move")
                    .call("_get_available_invoice_template_pdf_report_ids", &[], &Object::new())
                    .await?,
                "account.move._get_available_invoice_template_pdf_report_ids",
            )?;
            partner.set("available_invoice_template_pdf_report_ids", report_ids).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_display_invoice_template_pdf_report_id(self)` (partner.py:554):
    /// show PDF template selection if there are more than 1 template available
    /// for invoices.
    pub async fn _compute_display_invoice_template_pdf_report_id(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret> {
        Params::new(args, kwargs).done()?;
        for partner in recs.iter() {
            let reports = partner.recs("available_invoice_template_pdf_report_ids").await?;
            partner
                .set("display_invoice_template_pdf_report_id", Value::Bool(reports.len() > 1))
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_company_currency(self)` (partner.py:559).
    pub async fn _get_company_currency(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for partner in recs.iter() {
            let company_currency = partner.sudo(true).recs("company_id").await?.recs("currency_id").await?;
            // partner.sudo().company_id.currency_id or self.env.company.currency_id
            let currency = if !company_currency.is_empty() {
                company_currency
            } else {
                recs.env().company().await?.recs("currency_id").await?
            };
            partner.set("currency_id", id_or_false(&currency)?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_company_currency_sql(self, table)` (partner.py:563): the SQL term
    /// computing `currency_id` in database —
    /// `SQL("COALESCE(%s, %s)", table.company_id.currency_id,
    /// self.env.company.currency_id.id)`. The `compute_sql` hook receives the
    /// table token (contract §13) and returns the `[sql, params]` pair.
    pub async fn _get_company_currency_sql(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let table: Value = p.get("table", Value::Null)?;
        p.done()?;
        let table = odoo_orm::query::TableSQL::from_token(&table)?;
        let company_currency = table.get_path_sql("company_id.currency_id").await?;
        let env_currency_id = recs.env().company().await?.get("currency_id").await?;
        let sql = SQL::format("COALESCE(%s, %s)", [SqlArg::Sql(company_currency), SqlArg::Value(env_currency_id)])?;
        let (code, params) = sql.into_parts();
        Ok(Ret::Value(Value::from_vec(vec![Value::from(code), Value::from_vec(params)])))
    }
}

method! {
    /// `_compute_global_location_number(self)` (partner.py:694),
    /// `@api.depends('additional_identifiers')`.
    pub async fn _compute_global_location_number(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for partner in recs.iter() {
            let gln = ret_value(
                partner.call("_get_additional_identifier", &[v!("EAN_GLN")], &Object::new()).await?,
                "res.partner._get_additional_identifier",
            )?;
            partner.set("global_location_number", gln).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_global_location_number(self)` (partner.py:698).
    pub async fn _inverse_global_location_number(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for partner in recs.iter() {
            let gln = partner.get("global_location_number").await?;
            partner
                .call("_set_additional_identifier", &[v!("EAN_GLN"), gln], &Object::new())
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_bank_count(self)` (partner.py:702).
    pub async fn _compute_bank_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let mut group_kwargs = Object::new();
        group_kwargs.insert("domain".into(), v!([v!(["partner_id", "in", Value::from_vec(ids_value_list(recs)?)])]));
        group_kwargs.insert("groupby".into(), v!(["partner_id"]));
        group_kwargs.insert("aggregates".into(), v!(["__count"]));
        let bank_data = ret_value(
            recs.model("res.partner.bank").call("_read_group", &[], &group_kwargs).await?,
            "res.partner.bank._read_group",
        )?;
        // mapped_data = {partner.id: count for partner, count in bank_data}
        let mut mapped_data: Vec<(String, Value)> = Vec::new();
        for group in bank_data.as_slice().unwrap_or_default() {
            let parts = group.as_slice().unwrap_or_default();
            let partner = parts.first().cloned().unwrap_or(Value::Bool(false));
            let count = parts.get(1).cloned().unwrap_or(Value::Bool(false));
            mapped_data.push((
                ids_of_value(&partner)
                    .first()
                    .and_then(|id| db_id(id).ok())
                    .map(|id| id.to_string())
                    .unwrap_or_default(),
                count,
            ));
        }
        for partner in recs.iter() {
            let key = match partner.id() {
                Ok(id) => db_id(&id).map(|db| db.to_string()).unwrap_or_default(),
                Err(_) => String::new(),
            };
            let count = mapped_data
                .iter()
                .find(|(candidate, _)| *candidate == key)
                .map(|(_, count)| count.clone())
                .unwrap_or(Value::from(0));
            partner.set("bank_account_count", count).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_supplier_invoice_count(self)` (partner.py:709),
    /// `@api.depends_context('allowed_company_ids')`.
    pub async fn _compute_supplier_invoice_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // retrieve all children partners and prefetch 'parent_id' on them
        let all_partners = recs
            .with_context(vals! {"active_test": false})
            .search_fetch(&v!([v!(["id", "child_of", Value::from_vec(ids_value_list(recs)?)])]), Some(&["parent_id"]), 0, None, None)
            .await?;
        let companies = recs.env().companies().await?;
        let company_domain = ret_value(
            recs.model("account.move")
                .call("_check_company_domain", &[rec_ids_value(&companies)?], &Object::new())
                .await?,
            "account.move._check_company_domain",
        )?;
        let mut domain: Vec<Value> = vec![v!(["partner_id", "in", rec_ids_value(&all_partners)?])];
        domain.extend(company_domain.as_slice().unwrap_or_default().iter().cloned());
        domain.push(v!(["move_type", "in", v!(["in_invoice", "in_refund"])]));
        let mut group_kwargs = Object::new();
        group_kwargs.insert("domain".into(), Value::from_vec(domain));
        group_kwargs.insert("groupby".into(), v!(["partner_id"]));
        group_kwargs.insert("aggregates".into(), v!(["__count"]));
        let supplier_invoice_groups = ret_value(
            recs.model("account.move").call("_read_group", &[], &group_kwargs).await?,
            "account.move._read_group",
        )?;
        let self_ids: Vec<i64> = recs.int_ids()?;

        recs.set("supplier_invoice_count", Value::from(0)).await?;
        for group in supplier_invoice_groups.as_slice().unwrap_or_default() {
            let parts = group.as_slice().unwrap_or_default();
            let mut partner = recs_of_value(&parts.first().cloned().unwrap_or(Value::Bool(false)), recs, "res.partner");
            let count = i64_of(&parts.get(1).cloned().unwrap_or(Value::Bool(false)), "the group count")?;
            while !partner.is_empty() {
                if let Ok(id) = partner.id() {
                    if let Some(db) = id.as_i64() {
                        if self_ids.contains(&db) {
                            let current =
                                i64_of(&partner.get("supplier_invoice_count").await?, "supplier_invoice_count")?;
                            partner.set("supplier_invoice_count", Value::from(current + count)).await?;
                        }
                    }
                }
                partner = partner.recs("parent_id").await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_invoice_edi_format(self)` (partner.py:732),
    /// `@api.depends_context('company')`
    /// `@api.depends('country_code', 'commercial_partner_id.invoice_edi_format_store')`.
    pub async fn _compute_invoice_edi_format(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for partner in recs.iter() {
            let commercial_partner = partner.recs("commercial_partner_id").await?;
            if commercial_partner.is_empty() {
                partner.set("invoice_edi_format", Value::Bool(false)).await?;
            } else {
                let store = commercial_partner.get("invoice_edi_format_store").await?;
                if store.as_str() == Some("none") {
                    partner.set("invoice_edi_format", Value::Bool(false)).await?;
                } else if store.is_truthy() {
                    partner.set("invoice_edi_format", store).await?;
                } else {
                    let suggested = ret_value(
                        commercial_partner
                            .call("_get_suggested_invoice_edi_format", &[], &Object::new())
                            .await?,
                        "res.partner._get_suggested_invoice_edi_format",
                    )?;
                    partner.set("invoice_edi_format", suggested).await?;
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_invoice_edi_format(self)` (partner.py:739).
    pub async fn _inverse_invoice_edi_format(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for partner in recs.iter() {
            let edi_format = partner.get("invoice_edi_format").await?;
            let commercial_partner = partner.recs("commercial_partner_id").await?;
            let suggested = ret_value(
                commercial_partner
                    .call("_get_suggested_invoice_edi_format", &[], &Object::new())
                    .await?,
                "res.partner._get_suggested_invoice_edi_format",
            )?;
            let val_to_store = if edi_format == suggested {
                Value::Bool(false)
            } else if !edi_format.is_truthy() {
                v!("none")
            } else {
                edi_format.clone()
            };
            commercial_partner.set("invoice_edi_format_store", val_to_store).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_use_partner_credit_limit(self)` (partner.py:751),
    /// `@api.depends_context('company')`.
    pub async fn _compute_use_partner_credit_limit(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: company_limit = self._fields['credit_limit'].get_company_dependent_fallback(self)
        let credit_limit = recs.class().get_field("credit_limit")?;
        let company_limit = credit_limit.get_company_dependent_fallback(recs).await?;
        for partner in recs.iter() {
            let differs = !partner.get("credit_limit").await?.py_eq(&company_limit);
            partner.set("use_partner_credit_limit", Value::from(differs)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_use_partner_credit_limit(self)` (partner.py:756).
    pub async fn _inverse_use_partner_credit_limit(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let credit_limit = recs.class().get_field("credit_limit")?;
        let company_limit = credit_limit.get_company_dependent_fallback(recs).await?;
        for partner in recs.iter() {
            if !partner.get("use_partner_credit_limit").await?.is_truthy() {
                partner.set("credit_limit", company_limit.clone()).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_show_credit_limit(self)` (partner.py:763),
    /// `@api.depends_context('company')`.
    pub async fn _compute_show_credit_limit(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let show = recs.env().company().await?.get("account_use_credit_limit").await?;
        recs.set("show_credit_limit", show).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_application_statistics_hook(self)` (partner.py:766): hook for
    /// override, extending the application statistics of the base partner
    /// with the accounting counts.
    pub async fn _compute_application_statistics_hook(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // data_list = super()._compute_application_statistics_hook()
        let ret = cx.call_super(recs, args, kwargs).await?;
        let mut data_list = match ret {
            Ret::Value(value) => value.as_object().cloned().unwrap_or_default(),
            _ => Object::new(),
        };
        let has_group = ret_value(
            recs.env()
                .user()
                .call("has_group", &[v!("account.group_account_invoice")], &Object::new())
                .await?,
            "res.users.has_group",
        )?
        .is_truthy();
        if !has_group {
            return Ok(Ret::Value(Value::Object(data_list)));
        }
        for partner in recs.iter() {
            let count = ret_value(
                partner.call("_get_account_statistics_count", &[], &Object::new()).await?,
                "res.partner._get_account_statistics_count",
            )?;
            // self.filtered(lambda p: p._get_account_statistics_count())
            if count.is_truthy() {
                let key = db_id(&partner.id()?)?.to_string();
                let stat_info = v!({"icon": "edit_square", "value": count, "label": "Invoices/Bills/Mandates"});
                // data_list[partner.id].append(stat_info)
                let existing = data_list.get(&key).cloned().unwrap_or(v!([]));
                let mut list: Vec<Value> = existing.as_slice().unwrap_or_default().to_vec();
                list.push(stat_info);
                data_list.insert(key, Value::from_vec(list));
            }
        }
        Ok(Ret::Value(Value::Object(data_list)))
    }
}

method! {
    /// `_get_account_statistics_count(self)` (partner.py:775).
    pub async fn _get_account_statistics_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let move_count = i64_of(&recs.get("account_move_count").await?, "account_move_count")?;
        let supplier_count = i64_of(&recs.get("supplier_invoice_count").await?, "supplier_invoice_count")?;
        Ok(Ret::Value(Value::from(move_count + supplier_count)))
    }
}

method! {
    /// `_get_suggested_invoice_edi_format(self)` (partner.py:778): to override.
    pub async fn _get_suggested_invoice_edi_format(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        Ok(Ret::Value(Value::Bool(false)))
    }
}

method! {
    /// `_compute_partner_vat_placeholder(self)` (partner.py:1238),
    /// `@api.depends('country_id')`.
    pub async fn _compute_partner_vat_placeholder(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for partner in recs.iter() {
            let mut expected_vat = String::new();
            let country = partner.recs("country_id").await?;
            if !country.is_empty() {
                let code = country.get("code").await?.to_string().to_lowercase();
                if let Some(vat) = super::ref_vat(&code) {
                    expected_vat = vat.to_string();
                }
            }
            // partner.partner_vat_placeholder = self.env._(expected_vat or '')
            partner.set("partner_vat_placeholder", Value::from(expected_vat)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_duplicate_bank_partner_ids(self)` (partner.py:1247),
    /// `@api.depends('bank_ids.duplicate_bank_partner_ids')`.
    pub async fn _compute_duplicate_bank_partner_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for partner in recs.iter() {
            let banks = partner.recs("bank_ids").await?;
            let duplicates = banks.mapped_recs("duplicate_bank_partner_ids").await?;
            partner.set("duplicate_bank_partner_ids", rec_ids_value(&duplicates)?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_account_move_count(self)` (partner.py:1251).
    pub async fn _compute_account_move_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // retrieve all children partners and prefetch 'parent_id' on them
        let all_partners = recs
            .with_context(vals! {"active_test": false})
            .search_fetch(&v!([v!(["id", "child_of", Value::from_vec(ids_value_list(recs)?)])]), Some(&["parent_id"]), 0, None, None)
            .await?;
        let mut group_kwargs = Object::new();
        group_kwargs.insert(
            "domain".into(),
            v!([
                v!(["partner_id", "in", rec_ids_value(&all_partners)?]),
                v!(["move_type", "in", v!(["out_invoice", "out_refund"])]),
            ]),
        );
        group_kwargs.insert("groupby".into(), v!(["partner_id"]));
        group_kwargs.insert("aggregates".into(), v!(["__count"]));
        let account_move_groups = ret_value(
            recs.model("account.move").call("_read_group", &[], &group_kwargs).await?,
            "account.move._read_group",
        )?;
        let self_ids: Vec<i64> = recs.int_ids()?;

        recs.set("account_move_count", Value::from(0)).await?;
        for group in account_move_groups.as_slice().unwrap_or_default() {
            let parts = group.as_slice().unwrap_or_default();
            let mut partner = recs_of_value(&parts.first().cloned().unwrap_or(Value::Bool(false)), recs, "res.partner");
            let count = i64_of(&parts.get(1).cloned().unwrap_or(Value::Bool(false)), "the group count")?;
            while !partner.is_empty() {
                if let Ok(id) = partner.id() {
                    if let Some(db) = id.as_i64() {
                        if self_ids.contains(&db) {
                            let current = i64_of(&partner.get("account_move_count").await?, "account_move_count")?;
                            partner.set("account_move_count", Value::from(current + count)).await?;
                        }
                    }
                }
                partner = partner.recs("parent_id").await?;
            }
        }
        Ok(Ret::None)
    }
}
