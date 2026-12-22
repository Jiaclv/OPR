//! The quick-edit methods of `account.move`
//! (`odoo/addons/account/models/account_move.py` lines 4577-4745): the most
//! frequent account and taxes of a partner, the quick-edit suggestions and
//! the `quick_edit_total_amount` onchanges.

use chrono::Duration;

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::fields_temporal::date_context_today;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::{call_recs, call_value, ids_value_list, rec_ids_value};

method! {
    /// `_get_frequent_account_and_taxes(self, company_id, partner_id, move_type)`
    /// — `@api.model` (account_move.py:4578): the most used accounts and taxes
    /// for a given partner and company, eventually filtered according to the
    /// move type.
    pub async fn _get_frequent_account_and_taxes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let company_id: Value = p.get("company_id", Value::Bool(false))?;
        let partner_id: Value = p.get("partner_id", Value::Bool(false))?;
        let move_type: Value = p.get("move_type", Value::Bool(false))?;
        p.done()?;
        if !partner_id.is_truthy() {
            return Ok(Ret::Value(Value::Tuple(vec![v!(0), Value::Bool(false), Value::Bool(false)])));
        }
        let aml_model = recs.model("account.move.line");
        let mut domain_items = Vec::new();
        // *self.env['account.move.line']._check_company_domain(company_id)
        let company_domain = call_value(
            aml_model.call("_check_company_domain", &[company_id.clone()], &Object::new()).await?,
        );
        if let Some(leaves) = company_domain.as_slice() {
            domain_items.extend(leaves.iter().cloned());
        }
        domain_items.push(v!(["partner_id", "=", partner_id]));
        // ('date', '>=', date.today() - timedelta(days=365 * 2))
        let two_years_ago = chrono::Local::now().date_naive() - Duration::days(365 * 2);
        domain_items.push(v!(["date", ">=", Value::from(two_years_ago)]));
        let move_model = recs.model("account.move");
        let inbound_types = call_value(
            move_model.call("get_inbound_types", &[v!(true)], &Object::new()).await?,
        );
        let outbound_types = call_value(
            move_model.call("get_outbound_types", &[v!(true)], &Object::new()).await?,
        );
        let in_types = |types: &Value, move_type: &Value| {
            types
                .as_slice()
                .unwrap_or_default()
                .iter()
                .any(|item| item.py_eq(move_type))
        };
        if in_types(&inbound_types, &move_type) {
            domain_items.push(v!(["account_id.internal_group", "=", "income"]));
        } else if in_types(&outbound_types, &move_type) {
            domain_items.push(v!(["account_id.internal_group", "=", "expense"]));
        }
        let domain = Value::from_vec(domain_items);

        // query = self.env['account.move.line']._search(domain, bypass_access=True)
        let query = aml_model
            ._search(&Domain::new(&domain)?, 0, None, None, true, true)
            .await?;
        let account_code = recs
            .model("account.account")
            ._field_to_sql("account_move_line__account_id", "code", Some(&query))
            .await?;
        let from_clause = query.from_clause()?;
        // Python: `query.where_clause or SQL("TRUE")`
        let where_clause = {
            let where_clause = query.where_clause()?;
            if where_clause.is_truthy() {
                where_clause
            } else {
                odoo_tools::sql::SQL::new("TRUE")?
            }
        };
        // The Python query passes named arguments (`account_code=account_code`,
        // `from_clause=...`, `where_clause=...`); the named placeholders are
        // converted to positional ones, in the order of the text (account_code
        // appears in the SELECT and in the GROUP BY).
        let sql = odoo_tools::sql::SQL::format(
            r#"
            SELECT COUNT(foo.id), foo.account_id, foo.taxes
              FROM (
                         SELECT account_move_line__account_id.id AS account_id,
                                %s AS code,
                                account_move_line.id,
                                ARRAY_AGG(tax_rel.account_tax_id) FILTER (WHERE tax_rel.account_tax_id IS NOT NULL) AS taxes
                           FROM %s
                      LEFT JOIN account_move_line_account_tax_rel tax_rel ON account_move_line.id = tax_rel.account_move_line_id
                          WHERE %s
                       GROUP BY account_move_line__account_id.id,
                                %s,
                                account_move_line.id
                   ) AS foo
              GROUP BY foo.account_id, foo.taxes
              ORDER BY COUNT(foo.id) DESC, taxes ASC NULLS LAST
                 LIMIT 1
            "#,
            [
                account_code.clone().into(),
                from_clause.into(),
                where_clause.into(),
                account_code.into(),
            ],
        )?;
        let rows = recs.env().execute_query(&sql).await?;
        // return rows[0] if rows else (0, False, False)
        match rows.into_iter().next() {
            Some(row) => Ok(Ret::Value(Value::Tuple(row))),
            None => Ok(Ret::Value(Value::Tuple(vec![
                v!(0),
                Value::Bool(false),
                Value::Bool(false),
            ]))),
        }
    }
}

method! {
    /// `_get_quick_edit_suggestions(self)` (account_move.py:4621): a dict with
    /// the suggested values when creating a new line with the
    /// `quick_edit_total_amount` set, or `False`.
    pub async fn _get_quick_edit_suggestions(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        // if not self.quick_edit_mode or not self.quick_edit_total_amount
        let quick_edit_mode = recs.get("quick_edit_mode").await?;
        let quick_edit_total_amount = recs.get("quick_edit_total_amount").await?;
        if !quick_edit_mode.is_truthy() || !quick_edit_total_amount.is_truthy() {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        let tuple = call_value(
            recs
                .call(
                    "_get_frequent_account_and_taxes",
                    &[
                        recs.recs("company_id").await?.get("id").await?,
                        recs.recs("partner_id").await?.get("id").await?,
                        recs.get("move_type").await?,
                    ],
                    &Object::new(),
                )
                .await?,
        );
        let parts = tuple.as_slice().map(|items| items.to_vec()).unwrap_or_default();
        let count = parts.first().cloned().unwrap_or(Value::Bool(false));
        let mut account_id = parts.get(1).cloned().unwrap_or(Value::Bool(false));
        let tax_ids = parts.get(2).cloned().unwrap_or(Value::Bool(false));
        let tax_model = recs.model("account.tax");
        let taxes = if count.is_truthy() {
            // taxes = self.env['account.tax'].browse(tax_ids)
            tax_model.browse(super::ids_of_value(&tax_ids))
        } else {
            let journal = recs.recs("journal_id").await?;
            let default_account = journal.recs("default_account_id").await?;
            account_id = default_account.get("id").await?;
            let tax_use = if is_sale_document(recs, true).await? { "sale" } else { "purchase" };
            let mut taxes = default_account
                .recs("tax_ids")
                .await?
                .filtered(|tax| {
                    let tax_use = tax_use;
                    Box::pin(async move {
                        let type_tax_use = tax.get("type_tax_use").await?;
                        Ok(type_tax_use == Value::from(tax_use))
                    })
                })
                .await?;
            if taxes.is_empty() {
                // self.journal_id.company_id.account_sale_tax_id if
                // self.journal_id.type == 'sale' else ...account_purchase_tax_id
                let company = journal.recs("company_id").await?;
                let journal_type = journal.get("type").await?;
                let fallback = if journal_type == v!("sale") {
                    company.recs("account_sale_tax_id").await?
                } else {
                    company.recs("account_purchase_tax_id").await?
                };
                taxes = fallback;
            }
            // taxes = self.fiscal_position_id.map_tax(taxes)
            let fiscal_position = recs.recs("fiscal_position_id").await?;
            call_recs(
                fiscal_position.call("map_tax", &[rec_ids_value(&taxes)?], &Object::new()).await?,
                &tax_model,
            )
        };
        let term = recs.recs("invoice_payment_term_id").await?;
        let early_discount = term.get("early_discount").await?;
        let discount_percentage = if early_discount.is_truthy() {
            term.get("discount_percentage").await?
        } else {
            v!(0)
        };
        // remaining_amount = self.quick_edit_total_amount -
        //                    self.tax_totals['total_amount_currency']
        let tax_totals = recs.get("tax_totals").await?;
        let total_amount_currency = tax_totals
            .get("total_amount_currency")
            .and_then(Value::as_f64)
            .ok_or_else(|| OdooError::internal("KeyError: 'total_amount_currency'"))?;
        let quick_edit_total = quick_edit_total_amount
            .to_f64()
            .ok_or_else(|| OdooError::internal("quick_edit_total_amount must be a float"))?;
        let remaining_amount = quick_edit_total - total_amount_currency;

        let price_untaxed = if discount_percentage.is_truthy()
            && term.get("early_pay_discount_computation").await? == v!("mixed")
            && taxes.len() == 1
            && taxes.get("amount_type").await? == v!("percent")
        {
            // price_untaxed = self.currency_id.round(remaining_amount /
            //     (((1.0 - discount_percentage / 100.0) * (taxes.amount / 100.0)) + 1.0))
            let amount = taxes
                .get("amount")
                .await?
                .to_f64()
                .ok_or_else(|| OdooError::internal("tax amount must be a float"))?;
            let discount_percentage = discount_percentage
                .to_f64()
                .ok_or_else(|| OdooError::internal("discount_percentage must be a float"))?;
            let currency = recs.recs("currency_id").await?;
            call_value(
                currency
                    .call(
                        "round",
                        &[Value::from(
                            remaining_amount
                                / (((1.0 - discount_percentage / 100.0) * (amount / 100.0)) + 1.0),
                        )],
                        &Object::new(),
                    )
                    .await?,
            )
        } else {
            // price_untaxed = taxes.with_context(force_price_include=True)
            //                      .compute_all(remaining_amount)['total_excluded']
            let taxes = taxes.with_context(vals! {"force_price_include": true});
            let result = call_value(
                taxes.call("compute_all", &[Value::from(remaining_amount)], &Object::new()).await?,
            );
            result
                .get("total_excluded")
                .cloned()
                .ok_or_else(|| OdooError::internal("KeyError: 'total_excluded'"))?
        };
        Ok(Ret::Value(v!({
            "account_id": account_id,
            "tax_ids": ids_value_list(&taxes),
            "price_unit": price_untaxed,
        })))
    }
}

method! {
    /// `_quick_edit_mode_suggest_invoice_date(self)` —
    /// `@api.onchange('quick_edit_mode', 'journal_id', 'company_id')`
    /// (account_move.py:4676): suggest the Customer Invoice/Vendor Bill date
    /// based on previous invoice and lock dates.
    pub async fn _quick_edit_mode_suggest_invoice_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for record in recs.iter() {
            let quick_edit_mode = record.get("quick_edit_mode").await?;
            let invoice_date = record.get("invoice_date").await?;
            if quick_edit_mode.is_truthy() && !invoice_date.is_truthy() {
                let mut invoice_date = Value::from(date_context_today(&record, None).await?);
                let journal_id = record.recs("journal_id").await?.get("id").await?;
                let company_id = record.recs("company_id").await?.get("id").await?;
                let prev_move = record
                    .search(
                        &v!([
                            v!(["state", "=", "posted"]),
                            v!(["journal_id", "=", journal_id]),
                            v!(["company_id", "=", company_id]),
                            v!(["invoice_date", "!=", Value::Bool(false)]),
                        ]),
                        0,
                        Some(1),
                        None,
                    )
                    .await?;
                if !prev_move.is_empty() {
                    let ret = record
                        .call(
                            "_get_accounting_date",
                            &[prev_move.get("invoice_date").await?, Value::Bool(false)],
                            &Object::new(),
                        )
                        .await?;
                    invoice_date = call_value(ret);
                }
                record.set("invoice_date", invoice_date).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_quick_edit_total_amount(self)` —
    /// `@api.onchange('quick_edit_total_amount', 'partner_id')`
    /// (account_move.py:4691): create a new line with the suggested values
    /// (for the account, the price_unit, and the tax) such that the total
    /// amount matches the quick total amount.
    pub async fn _onchange_quick_edit_total_amount(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let quick_edit_total_amount = recs.get("quick_edit_total_amount").await?;
        let quick_edit_mode = recs.get("quick_edit_mode").await?;
        let invoice_line_ids = recs.recs("invoice_line_ids").await?;
        if !quick_edit_total_amount.is_truthy() || !quick_edit_mode.is_truthy() || !invoice_line_ids.is_empty() {
            return Ok(Ret::None);
        }
        let suggestions = recs.get("quick_encoding_vals").await?;
        // self.invoice_line_ids = [Command.clear()]
        recs.set("invoice_line_ids", Value::from_vec(vec![Value::from(Command::Clear)]))
            .await?;
        // self.invoice_line_ids += self.env['account.move.line'].new({...})
        let suggestions = suggestions
            .as_object()
            .ok_or_else(|| OdooError::internal("quick_encoding_vals must be a dict"))?;
        let new_line = recs
            .model("account.move.line")
            .new_record(
                vals! {
                    "partner_id": rec_ids_value(&recs.recs("partner_id").await?)?,
                    "account_id": suggestions.req("account_id")?.clone(),
                    "currency_id": recs.recs("currency_id").await?.get("id").await?,
                    "price_unit": suggestions.req("price_unit")?.clone(),
                    "tax_ids": Value::from_vec(vec![Value::from_vec(vec![
                        Value::Int(Command::Set.code()),
                        v!(0),
                        Value::from_vec(
                            suggestions.ids("tax_ids")?.into_iter().map(Value::Int).collect::<Vec<_>>(),
                        ),
                    ])]),
                },
                None,
                None,
            )
            .await?;
        let current = recs.recs("invoice_line_ids").await?;
        let combined = current.concat_one(&new_line)?;
        // Python assigns the recordset; the port assigns its ids (contract §14)
        recs.set("invoice_line_ids", ids_value_list(&combined)).await?;
        recs.call("_check_total_amount", &[quick_edit_total_amount], &Object::new())
            .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_quick_edit_line_ids(self)` —
    /// `@api.onchange('invoice_line_ids')` (account_move.py:4714).
    pub async fn _onchange_quick_edit_line_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let quick_encode_suggestion = recs.env().context().get("quick_encoding_vals").cloned();
        let quick_edit_total_amount = recs.get("quick_edit_total_amount").await?;
        let quick_edit_mode = recs.get("quick_edit_mode").await?;
        let invoice_line_ids = recs.recs("invoice_line_ids").await?;
        let price_unit_matches = match (&quick_encode_suggestion, invoice_line_ids.ids().last()) {
            (Some(suggestion), Some(_)) => {
                let suggested_price_unit = suggestion
                    .get("price_unit")
                    .cloned()
                    .ok_or_else(|| OdooError::internal("KeyError: 'price_unit'"))?;
                let last_line = invoice_line_ids.at(-1)?;
                let last_price_unit = last_line.get("price_unit").await?;
                // `not quick_encode_suggestion['price_unit'] == ...price_unit`
                suggested_price_unit.py_eq(&last_price_unit)
            }
            _ => false,
        };
        if !quick_edit_total_amount.is_truthy()
            || !quick_edit_mode.is_truthy()
            || invoice_line_ids.is_empty()
            || quick_encode_suggestion.as_ref().map(Value::is_truthy) != Some(true)
            || !price_unit_matches
        {
            return Ok(Ret::None);
        }
        recs.call("_check_total_amount", &[quick_edit_total_amount], &Object::new())
            .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_check_total_amount(self, amount_total)` (account_move.py:4726):
    /// verify that the total amount corresponds to the expected total amount;
    /// rounding errors are compensated on the first tax group of the
    /// "Untaxed Amount" subtotal.
    pub async fn _check_total_amount(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let amount_total: Value = p.get("amount_total", Value::Bool(false))?;
        p.done()?;
        let tax_totals_value = recs.get("tax_totals").await?;
        if !tax_totals_value.is_truthy() || !amount_total.is_truthy() {
            return Ok(Ret::None);
        }
        let mut totals = tax_totals_value
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("tax_totals must be a dict"))?;
        let total_amount_currency = totals
            .get("total_amount_currency")
            .and_then(Value::as_f64)
            .ok_or_else(|| OdooError::internal("KeyError: 'total_amount_currency'"))?;
        let tax_amount_rounding_error = amount_total
            .to_f64()
            .ok_or_else(|| OdooError::internal("amount_total must be a float"))?
            - total_amount_currency;
        let rounding = recs
            .recs("currency_id")
            .await?
            .get("rounding")
            .await?
            .to_f64()
            .ok_or_else(|| OdooError::internal("currency rounding must be a float"))?;
        if !odoo_tools::float_utils::float_is_zero(tax_amount_rounding_error, None, Some(rounding))? {
            let subtotals = totals
                .get_mut("subtotals")
                .and_then(Value::as_array_mut)
                .ok_or_else(|| OdooError::internal("KeyError: 'subtotals'"))?;
            for subtotal in subtotals.iter_mut() {
                let name = subtotal.get("name").and_then(Value::as_str).unwrap_or("");
                if name == "Untaxed Amount" {
                    if subtotal.get("tax_groups").map(Value::is_truthy).unwrap_or(false) {
                        let tax_groups_value = subtotal
                            .get("tax_groups")
                            .cloned()
                            .ok_or_else(|| OdooError::internal("KeyError: 'tax_groups'"))?;
                        let mut tax_groups = tax_groups_value
                            .as_array()
                            .cloned()
                            .ok_or_else(|| OdooError::internal("KeyError: 'tax_groups'"))?;
                        let first_group = tax_groups
                            .first_mut()
                            .and_then(Value::as_object_mut)
                            .ok_or_else(|| OdooError::internal("KeyError: 'tax_groups'"))?;
                        let tax_amount = first_group
                            .get("tax_amount_currency")
                            .and_then(Value::as_f64)
                            .ok_or_else(|| OdooError::internal("KeyError: 'tax_amount_currency'"))?;
                        first_group.insert(
                            "tax_amount_currency".to_string(),
                            Value::from(tax_amount + tax_amount_rounding_error),
                        );
                        if let Some(subtotal_obj) = subtotal.as_object_mut() {
                            subtotal_obj.insert("tax_groups".to_string(), Value::Array(tax_groups));
                        }
                    }
                    totals.insert("total_amount_currency".to_string(), amount_total.clone());
                    recs.set("tax_totals", Value::Object(totals)).await?;
                    break;
                }
            }
        }
        Ok(Ret::None)
    }
}

/// `mv.is_sale_document(include_receipts)` through the dynamic dispatch (the
/// Python method is defined after line 6054, unit account-mdl-account_move_7).
pub(crate) async fn is_sale_document(mv: &Records, include_receipts: bool) -> OdooResult<bool> {
    let ret = mv
        .call("is_sale_document", &[Value::from(include_receipts)], &Object::new())
        .await?;
    Ok(call_value(ret).is_truthy())
}

/// `mv.is_purchase_document(include_receipts)` through the dynamic dispatch
/// (the Python method is defined after line 6054, unit
/// account-mdl-account_move_7).
pub(crate) async fn is_purchase_document(mv: &Records, include_receipts: bool) -> OdooResult<bool> {
    let ret = mv
        .call("is_purchase_document", &[Value::from(include_receipts)], &Object::new())
        .await?;
    Ok(call_value(ret).is_truthy())
}
