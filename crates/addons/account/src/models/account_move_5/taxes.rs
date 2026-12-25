//! The tax-computation helpers of `account.move`
//! (`odoo/addons/account/models/account_move.py` lines 5159-5528): the
//! deprecated aggregated-taxes helper and the early-payment-discount
//! counterpart journal items.
//!
//! Python groups dicts by `frozendict` and dicts of results by records; the
//! port keys those maps by the canonical JSON of the value (sorted keys,
//! `dumps_sorted_ascii`), the same keying [`odoo_orm::records::Records::grouped`]
//! uses for `grouped()`.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::{call_recs, call_value, dumps_sorted_ascii, grouping_key, ids_of_value, rec_ids_value};

method! {
    /// `_prepare_tax_lines_for_taxes_computation(self, tax_amls,
    /// round_from_tax_lines)` (account_move.py:5163).
    ///
    /// Python takes the `tax_amls` recordset; the port takes its ids
    /// (contract §14).
    pub async fn _prepare_tax_lines_for_taxes_computation(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let tax_amls: Value = p.get("tax_amls", Value::Bool(false))?;
        let round_from_tax_lines: Value = p.get("round_from_tax_lines", Value::Bool(false))?;
        p.done()?;
        if !round_from_tax_lines.is_truthy() {
            return Ok(Ret::Value(Value::Array(Vec::new())));
        }
        let mut tax_lines = Vec::new();
        for aml_id in ids_of_value(&tax_amls) {
            let ret = recs
                .call(
                    "_prepare_tax_line_for_taxes_computation",
                    &[Value::from_vec(vec![aml_id.to_value()])],
                    &Object::new(),
                )
                .await?;
            tax_lines.push(call_value(ret));
        }
        Ok(Ret::Value(Value::Array(tax_lines)))
    }
}

method! {
    /// `_prepare_invoice_aggregated_taxes(self, filter_invl_to_apply=None,
    /// filter_tax_values_to_apply=None, grouping_key_generator=None,
    /// round_from_tax_lines=None, postfix_function=None)`
    /// (account_move.py:5168): this method is deprecated and will be removed
    /// in the next version.
    ///
    /// The Python parameters `filter_invl_to_apply`,
    /// `filter_tax_values_to_apply`, `grouping_key_generator` and
    /// `postfix_function` are callables, which have no `Value` representation
    /// (contract §13): the port keeps the no-callable path and only them as
    /// `todo!()`.
    pub async fn _prepare_invoice_aggregated_taxes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let filter_invl_to_apply: Value = p.opt("filter_invl_to_apply")?.unwrap_or(Value::Bool(false));
        let filter_tax_values_to_apply: Value = p.opt("filter_tax_values_to_apply")?.unwrap_or(Value::Bool(false));
        let grouping_key_generator: Value = p.opt("grouping_key_generator")?.unwrap_or(Value::Bool(false));
        let round_from_tax_lines: Value = p.opt("round_from_tax_lines")?.unwrap_or(Value::Bool(false));
        let postfix_function: Value = p.opt("postfix_function")?.unwrap_or(Value::Bool(false));
        p.done()?;
        recs.ensure_one()?;
        if filter_invl_to_apply.is_truthy()
            || filter_tax_values_to_apply.is_truthy()
            || grouping_key_generator.is_truthy()
            || postfix_function.is_truthy()
        {
            todo!(
                "TODO(port): account_move.py:5168 callable parameters (filter_invl_to_apply, \
                 filter_tax_values_to_apply, grouping_key_generator, postfix_function) have no \
                 Value representation (contract §13)"
            );
        }
        // if round_from_tax_lines is None:
        //     round_from_tax_lines = filter_tax_values_to_apply or filter_invl_to_apply
        // (both falsy on the no-callable path)
        let round_from_tax_lines = round_from_tax_lines.is_truthy();
        let account_tax = recs.model("account.tax");
        let line_ids = recs.recs("line_ids").await?;
        // base_amls = self.line_ids.filtered(lambda x: x.display_type == 'product' and ...)
        let base_amls = line_ids
            .filtered(|x| {
                Box::pin(async move { Ok(x.get("display_type").await? == v!("product")) })
            })
            .await?;
        // base_lines = [self._prepare_product_base_line_for_taxes_computation(x) for x in base_amls]
        let mut base_line_items = Vec::with_capacity(base_amls.len());
        for aml in base_amls.iter() {
            let ret = recs
                .call(
                    "_prepare_product_base_line_for_taxes_computation",
                    &[rec_ids_value(&aml)?],
                    &Object::new(),
                )
                .await?;
            base_line_items.push(call_value(ret));
        }
        let base_lines = Value::from_vec(base_line_items);
        // tax_amls = self.line_ids.filtered('tax_repartition_line_id')
        let tax_amls = line_ids.filtered_field("tax_repartition_line_id").await?;
        let tax_lines = call_value(
            recs
                .call(
                    "_prepare_tax_lines_for_taxes_computation",
                    &[rec_ids_value(&tax_amls)?, Value::from(round_from_tax_lines)],
                    &Object::new(),
                )
                .await?,
        );
        let company_id = rec_ids_value(&recs.recs("company_id").await?)?;
        account_tax
            .call("_add_tax_details_in_base_lines", &[base_lines.clone(), company_id.clone()], &Object::new())
            .await?;
        // if postfix_function: postfix_function(base_lines) — covered by the
        // callable-parameter todo! above
        account_tax
            .call(
                "_round_base_lines_tax_details",
                &[base_lines.clone(), company_id.clone()],
                &vals! {"tax_lines": tax_lines.clone()},
            )
            .await?;

        // Retro-compatibility with previous aggregator.
        let mut results = vals! {
            "base_amount_currency": 0.0,
            "base_amount": 0.0,
            "tax_amount_currency": 0.0,
            "tax_amount": 0.0,
            "tax_details_per_record": Value::Object(Object::new()),
            "base_lines": base_lines.clone(),
        };

        // def total_grouping_function(base_line, tax_data):
        //     if tax_data:
        //         return not filter_tax_values_to_apply or filter_tax_values_to_apply(base_line, tax_data)
        // (no filter here: keep every grouping with a truthy tax_data)
        let base_lines_aggregated_values = aggregate_base_lines_tax_details(
            &account_tax,
            &base_lines,
            crate::models::account_tax_3::aggregate::Grouping::Global,
        )
        .await?;
        // Report the total amounts.
        {
            let pairs = base_lines_aggregated_values
                .as_slice()
                .map(|items| items.to_vec())
                .unwrap_or_default();
            for pair in pairs {
                let base_line = pair.idx(0).cloned().unwrap_or(Value::Bool(false));
                let aggregated_values = pair.idx(1).cloned().unwrap_or(Value::Object(Object::new()));
                // record = base_line['record']; keyed by its canonical JSON
                let record = base_line.get("record").cloned().unwrap_or(Value::Bool(false));
                let record_key = dumps_sorted_ascii(&record);
                let tax_details_per_record = results
                    .get_mut("tax_details_per_record")
                    .and_then(Value::as_object_mut)
                    .ok_or_else(|| OdooError::internal("results must carry tax_details_per_record"))?;
                let base_line_results = tax_details_per_record
                    .entry(record_key)
                    .or_insert_with(|| {
                        v!({
                            "base_amount_currency": 0.0,
                            "base_amount": 0.0,
                            "tax_amount_currency": 0.0,
                            "tax_amount": 0.0,
                        })
                    })
                    .clone();
                let mut base_line_results = base_line_results
                    .as_object()
                    .cloned()
                    .ok_or_else(|| OdooError::internal("tax_details_per_record entries must be dicts"))?;
                base_line_results.insert("base_line".to_string(), base_line.clone());
                if let Some(entries) = aggregated_values.as_object() {
                    for (_grouping_key, values) in entries {
                        // if grouping_key: — the key string holds the canonical
                        // JSON of the Python grouping-key value
                        let key_value = parse_grouping_key(_grouping_key)?;
                        if key_value.is_truthy() {
                            for key in ["base_amount", "base_amount_currency", "tax_amount", "tax_amount_currency"] {
                                let current = base_line_results
                                    .get(key)
                                    .and_then(Value::as_f64)
                                    .ok_or_else(|| OdooError::internal(format!("missing {key}")))?;
                                let increment = values
                                    .get(key)
                                    .and_then(Value::as_f64)
                                    .ok_or_else(|| OdooError::internal(format!("missing {key}")))?;
                                base_line_results.insert(key.to_string(), Value::from(current + increment));
                            }
                        }
                    }
                }
                let tax_details_per_record = results
                    .get_mut("tax_details_per_record")
                    .and_then(Value::as_object_mut)
                    .ok_or_else(|| OdooError::internal("results must carry tax_details_per_record"))?;
                tax_details_per_record.insert(dumps_sorted_ascii(&record), Value::Object(base_line_results));
            }
        }

        let values_per_grouping_key = call_value(
            account_tax
                .call("_aggregate_base_lines_aggregated_values", &[base_lines_aggregated_values.clone()], &Object::new())
                .await?,
        );
        if let Some(entries) = values_per_grouping_key.as_object() {
            for (_grouping_key, values) in entries {
                let key_value = parse_grouping_key(_grouping_key)?;
                if key_value.is_truthy() {
                    for key in ["base_amount", "base_amount_currency", "tax_amount", "tax_amount_currency"] {
                        let current = results
                            .get(key)
                            .and_then(Value::as_f64)
                            .ok_or_else(|| OdooError::internal(format!("missing {key}")))?;
                        let increment = values
                            .get(key)
                            .and_then(Value::as_f64)
                            .ok_or_else(|| OdooError::internal(format!("missing {key}")))?;
                        results.insert(key.to_string(), Value::from(current + increment));
                    }
                }
            }
        }

        // Same with the custom grouping_key passed as parameter:
        // `tax_details_grouping_function` without a `grouping_key_generator`
        // keeps every entry of the total grouping under its `tax` key.
        let base_lines_aggregated_values = aggregate_base_lines_tax_details(
            &account_tax,
            &base_lines,
            crate::models::account_tax_3::aggregate::Grouping::TaxDetails,
        )
        .await?;
        {
            let pairs = base_lines_aggregated_values
                .as_slice()
                .map(|items| items.to_vec())
                .unwrap_or_default();
            for pair in pairs {
                let base_line = pair.idx(0).cloned().unwrap_or(Value::Bool(false));
                let aggregated_values = pair.idx(1).cloned().unwrap_or(Value::Object(Object::new()));
                let record = base_line.get("record").cloned().unwrap_or(Value::Bool(false));
                let record_key = dumps_sorted_ascii(&record);
                let tax_details_per_record = results
                    .get_mut("tax_details_per_record")
                    .and_then(Value::as_object_mut)
                    .ok_or_else(|| OdooError::internal("results must carry tax_details_per_record"))?;
                let base_line_results = tax_details_per_record
                    .entry(record_key.clone())
                    .or_insert_with(|| {
                        v!({
                            "base_amount_currency": 0.0,
                            "base_amount": 0.0,
                            "tax_amount_currency": 0.0,
                            "tax_amount": 0.0,
                        })
                    })
                    .clone();
                let mut base_line_results = base_line_results
                    .as_object()
                    .cloned()
                    .ok_or_else(|| OdooError::internal("tax_details_per_record entries must be dicts"))?;
                let mut tax_details = Object::new();
                if let Some(entries) = aggregated_values.as_object() {
                    for (_grouping_key, values) in entries {
                        let key_value = parse_grouping_key(_grouping_key)?;
                        if !key_value.is_truthy() {
                            continue;
                        }
                        let mut values = values.clone();
                        // if isinstance(grouping_key, Mapping): values.update(grouping_key)
                        if let Some(grouping) = key_value.as_object() {
                            for (key, value) in grouping {
                                values.insert(key.clone(), value.clone());
                            }
                        }
                        tax_details.insert(_grouping_key.clone(), values);
                    }
                }
                base_line_results.insert("tax_details".to_string(), Value::Object(tax_details));
                let tax_details_per_record = results
                    .get_mut("tax_details_per_record")
                    .and_then(Value::as_object_mut)
                    .ok_or_else(|| OdooError::internal("results must carry tax_details_per_record"))?;
                tax_details_per_record.insert(record_key, Value::Object(base_line_results));
            }
        }

        let values_per_grouping_key = call_value(
            account_tax
                .call("_aggregate_base_lines_aggregated_values", &[base_lines_aggregated_values], &Object::new())
                .await?,
        );
        {
            let mut tax_details = Object::new();
            if let Some(entries) = values_per_grouping_key.as_object() {
                for (_grouping_key, values) in entries {
                    let key_value = parse_grouping_key(_grouping_key)?;
                    if !key_value.is_truthy() {
                        continue;
                    }
                    let mut values = values.clone();
                    if let Some(grouping) = key_value.as_object() {
                        for (key, value) in grouping {
                            values.insert(key.clone(), value.clone());
                        }
                    }
                    tax_details.insert(_grouping_key.clone(), values);
                }
            }
            results.insert("tax_details".to_string(), Value::Object(tax_details));
        }

        Ok(Ret::Value(Value::Object(results)))
    }
}

method! {
    /// `_get_invoice_counterpart_amls_for_early_payment_discount_per_payment_term_line(self)`
    /// (account_move.py:5275): helper to get the values to create the
    /// counterpart journal items on the register payment wizard and the bank
    /// reconciliation widget in case of an early payment discount.
    ///
    /// :return: A list of values to create the counterpart journal items
    /// split in 3 categories:
    ///     * term_lines:   The journal items containing the discount amounts
    ///                     for each receivable line when the discount
    ///                     computation is excluded / mixed.
    ///     * tax_lines:    The journal items acting as tax lines when the
    ///                     discount computation is included.
    ///     * base_lines:   The journal items acting as base for tax lines when
    ///                     the discount computation is included.
    ///
    /// Python keys the result dicts by the payment-term-line records and the
    /// inner dicts by `frozendict`s; the port keys them by the canonical JSON
    /// of the record ids / grouping dicts.
    pub async fn _get_invoice_counterpart_amls_for_early_payment_discount_per_payment_term_line(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;

        let company = recs.recs("company_id").await?;
        let line_ids = recs.recs("line_ids").await?;
        let payment_term_line = line_ids
            .filtered(|x| Box::pin(async move { Ok(x.get("display_type").await? == v!("payment_term")) }))
            .await?;
        // `res` keyed by the payment-term-line record: Python defaultdicts of
        // dicts; the port keys the entries by the canonical JSON of the
        // record ids and ensures them on access (defaultdict semantics)
        let ptl_key = dumps_sorted_ascii(&rec_ids_value(&payment_term_line)?);
        let mut res = Object::new();
        let mut term_lines = Object::new();
        term_lines.insert(ptl_key.clone(), Value::Object(Object::new()));
        res.insert("term_lines".to_string(), Value::Object(term_lines));
        res.insert("tax_lines".to_string(), Value::Object(Object::new()));
        res.insert("base_lines".to_string(), Value::Object(Object::new()));
        // Python defaultdicts: `res[key][payment_term_line]` creates the entry
        fn inner<'a>(res: &'a mut Object, key: &str) -> OdooResult<&'a mut Object> {
            res.get_mut(key)
                .and_then(Value::as_object_mut)
                .ok_or_else(|| OdooError::internal(format!("KeyError: {key:?}")))
        }

        let tax_lines = line_ids.filtered_field("tax_repartition_line_id").await?;
        let invoice_lines = line_ids
            .filtered(|x| Box::pin(async move { Ok(x.get("display_type").await? == v!("product")) }))
            .await?;
        let payment_term = recs.recs("invoice_payment_term_id").await?;
        let early_pay_discount_computation = payment_term.get("early_pay_discount_computation").await?;
        let discount_percentage = payment_term.get("discount_percentage").await?;
        // tax_lines_needed = early_pay_discount_computation == 'included' and invoice_lines.tax_ids
        let invoice_line_taxes = invoice_lines.mapped_recs("tax_ids").await?;
        let tax_lines_needed = early_pay_discount_computation == v!("included") && !invoice_line_taxes.is_empty();

        if !discount_percentage.is_truthy() {
            return Ok(Ret::Value(Value::Object(res)));
        }

        // Get the current tax amounts in the current invoice.
        // tax_amounts = defaultdict(lambda: {'amount_currency': 0.0, 'balance': 0.0,
        //                                   'analytic_distribution': False})
        let mut tax_amounts: Object = Object::new();
        for line in tax_lines.iter() {
            let tax_rep_id = id_of(&inverse_tax_rep(&line.recs("tax_repartition_line_id").await?).await?)
                .ok_or_else(|| OdooError::internal("tax repartition line has no id"))?;
            let entry = tax_amounts
                .entry(tax_rep_id.to_string())
                .or_insert_with(|| v!({"amount_currency": 0.0, "balance": 0.0, "analytic_distribution": Value::Bool(false)}))
                .clone();
            let mut entry = entry
                .as_object()
                .cloned()
                .ok_or_else(|| OdooError::internal("tax_amounts entries must be dicts"))?;
            let amount_currency = entry
                .get("amount_currency")
                .and_then(Value::as_f64)
                .ok_or_else(|| OdooError::internal("amount_currency must be a float"))?
                + line.get("amount_currency").await?.to_f64().unwrap_or(0.0);
            entry.insert("amount_currency".to_string(), Value::from(amount_currency));
            let balance = entry
                .get("balance")
                .and_then(Value::as_f64)
                .ok_or_else(|| OdooError::internal("balance must be a float"))?
                + line.get("balance").await?.to_f64().unwrap_or(0.0);
            entry.insert("balance".to_string(), Value::from(balance));
            entry.insert("analytic_distribution".to_string(), line.get("analytic_distribution").await?);
            tax_amounts.insert(tax_rep_id.to_string(), Value::Object(entry));
        }

        // base_lines = [{**self._prepare_product_base_line_for_taxes_computation(line),
        //                'is_refund': True, 'manual_total_excluded_currency': None,
        //                'manual_total_excluded': None, 'manual_tax_amounts': {}} ...]
        let mut base_line_items = Vec::with_capacity(invoice_lines.len());
        for line in invoice_lines.iter() {
            let prepared = call_value(
                recs
                    .call("_prepare_product_base_line_for_taxes_computation", &[rec_ids_value(&line)?], &Object::new())
                    .await?,
            );
            let mut base_line = prepared
                .as_object()
                .cloned()
                .ok_or_else(|| OdooError::internal("prepared base lines must be dicts"))?;
            base_line.insert("is_refund".to_string(), Value::Bool(true));
            base_line.insert("manual_total_excluded_currency".to_string(), Value::Null);
            base_line.insert("manual_total_excluded".to_string(), Value::Null);
            base_line.insert("manual_tax_amounts".to_string(), Value::Object(Object::new()));
            base_line_items.push(Value::Object(base_line));
        }
        let mut base_lines = base_line_items;
        for base_line in base_lines.iter_mut() {
            let base_line = base_line
                .as_object_mut()
                .ok_or_else(|| OdooError::internal("base lines must be dicts"))?;
            // base_line['tax_ids'] = base_line['tax_ids'].filtered(lambda t: t.amount_type != 'fixed')
            let tax_ids = base_line.get("tax_ids").cloned().unwrap_or(Value::Bool(false));
            let taxes = recs
                .model("account.tax")
                .browse(ids_of_value(&tax_ids))
                .filtered(|t| {
                    Box::pin(async move { Ok(t.get("amount_type").await? != v!("fixed")) })
                })
                .await?;
            base_line.insert("tax_ids".to_string(), rec_ids_value(&taxes)?);
            let remaining_part_to_consider = (100.0 - discount_percentage.to_f64().unwrap_or(0.0)) / 100.0;
            let price_unit = base_line
                .get("price_unit")
                .and_then(Value::as_f64)
                .ok_or_else(|| OdooError::internal("price_unit must be a float"))?;
            base_line.insert("price_unit".to_string(), Value::from(price_unit * remaining_part_to_consider));
        }
        let base_lines = Value::from_vec(base_lines);
        let account_tax = recs.model("account.tax");
        account_tax
            .call("_add_tax_details_in_base_lines", &[base_lines.clone(), rec_ids_value(&company)?], &Object::new())
            .await?;
        account_tax
            .call("_round_base_lines_tax_details", &[base_lines.clone(), rec_ids_value(&company)?], &Object::new())
            .await?;
        account_tax
            .call(
                "_add_accounting_data_in_base_lines_tax_details",
                &[base_lines.clone(), rec_ids_value(&company)?],
                &Object::new(),
            )
            .await?;

        let cash_discount_account = if call_value(recs.call("is_inbound", &[v!(true)], &Object::new()).await?).is_truthy() {
            company.recs("account_journal_early_pay_discount_loss_account_id").await?
        } else {
            company.recs("account_journal_early_pay_discount_gain_account_id").await?
        };
        // cash_discount_account = self.fiscal_position_id.map_account(cash_discount_account)
        let cash_discount_account = call_recs(
            recs
                .recs("fiscal_position_id")
                .await?
                .call("map_account", &[rec_ids_value(&cash_discount_account)?], &Object::new())
                .await?,
            &recs.model("account.account"),
        );

        let epd_analytic_distribution = call_value(
            recs
                .model("account.analytic.distribution.model")
                .call(
                    "_get_distribution",
                    &[v!({
                        "account_prefix": cash_discount_account.get("code").await?,
                        "company_id": recs.recs("company_id").await?.get("id").await?,
                        "partner_id": recs.recs("commercial_partner_id").await?.get("id").await?,
                        "partner_category_id": recs.recs("partner_id").await?.mapped("category_id").await?,
                    })],
                    &Object::new(),
                )
                .await?,
        );

        let mut bases_details: Object = Object::new();
        let term_amount_currency = payment_term_line.get("amount_currency").await?.to_f64().unwrap_or(0.0)
            - payment_term_line.get("discount_amount_currency").await?.to_f64().unwrap_or(0.0);
        let term_balance = payment_term_line.get("balance").await?.to_f64().unwrap_or(0.0)
            - payment_term_line.get("discount_balance").await?.to_f64().unwrap_or(0.0);
        // Compute the base amounts.
        let mut resulting_delta_base_details: Object = Object::new();
        let mut resulting_delta_tax_details: Object = Object::new();
        let direction_sign = recs.get("direction_sign").await?.to_f64().unwrap_or(0.0);
        if let Some(base_line_items) = base_lines.as_slice() {
            for base_line in base_line_items {
                let tax_details = base_line
                    .get("tax_details")
                    .cloned()
                    .ok_or_else(|| OdooError::internal("KeyError: 'tax_details'"))?;
                let invoice_line_value = base_line
                    .get("record")
                    .cloned()
                    .ok_or_else(|| OdooError::internal("KeyError: 'record'"))?;
                let invoice_line = recs
                    .model("account.move.line")
                    .browse(ids_of_value(&invoice_line_value));

                let mut grouping_dict = vals! {
                    "partner_id": base_line.get("partner_id").cloned().unwrap_or(Value::Bool(false)),
                    "currency_id": base_line.get("currency_id").cloned().unwrap_or(Value::Bool(false)),
                    "account_id": cash_discount_account.get("id").await?,
                    "analytic_distribution": {
                        let own = base_line.get("analytic_distribution").cloned().unwrap_or(Value::Bool(false));
                        if own.is_truthy() { own } else { epd_analytic_distribution.clone() }
                    },
                };
                if tax_lines_needed {
                    let taxes = recs
                        .model("account.tax")
                        .browse(ids_of_value(base_line.get("tax_ids").unwrap_or(&Value::Bool(false))));
                    let tax_tags = recs
                        .model("account.tax")
                        .browse(ids_of_value(base_line.get("tax_tag_ids").unwrap_or(&Value::Bool(false))));
                    grouping_dict.insert(
                        "tax_ids".to_string(),
                        set_command(rec_ids_value(&taxes)?),
                    );
                    grouping_dict.insert(
                        "tax_tag_ids".to_string(),
                        set_command(ids_value_of(&tax_tags).await?),
                    );
                }
                let grouping_json = grouping_key(&grouping_dict);
                let base_detail = resulting_delta_base_details
                    .entry(grouping_json.clone())
                    .or_insert_with(|| v!({"balance": 0.0, "amount_currency": 0.0}))
                    .clone();
                let mut base_detail = base_detail
                    .as_object()
                    .cloned()
                    .ok_or_else(|| OdooError::internal("base details must be dicts"))?;

                let total_excluded_currency = tax_details
                    .get("total_excluded_currency")
                    .and_then(Value::as_f64)
                    .ok_or_else(|| OdooError::internal("KeyError: 'total_excluded_currency'"))?;
                let total_excluded = tax_details
                    .get("total_excluded")
                    .and_then(Value::as_f64)
                    .ok_or_else(|| OdooError::internal("KeyError: 'total_excluded'"))?;
                let amount_currency = round_currency(
                    recs,
                    "currency_id",
                    direction_sign * total_excluded_currency
                        - invoice_line.get("amount_currency").await?.to_f64().unwrap_or(0.0),
                )
                .await?
                .to_f64()
                .unwrap_or(0.0);
                let balance = round_currency(
                    recs,
                    "company_currency_id",
                    direction_sign * total_excluded - invoice_line.get("balance").await?.to_f64().unwrap_or(0.0),
                )
                .await?
                .to_f64()
                .unwrap_or(0.0);

                let current_balance = base_detail.get("balance").and_then(Value::as_f64).unwrap_or(0.0);
                base_detail.insert("balance".to_string(), Value::from(current_balance + balance));
                let current_amount = base_detail.get("amount_currency").and_then(Value::as_f64).unwrap_or(0.0);
                base_detail.insert("amount_currency".to_string(), Value::from(current_amount + amount_currency));
                let base_detail = Value::Object(base_detail);
                resulting_delta_base_details.insert(grouping_json.clone(), base_detail.clone());
                bases_details.insert(grouping_json, base_detail);
            }
        }

        let amount_total = recs.get("amount_total").await?.to_f64().unwrap_or(0.0);
        if amount_total == 0.0 {
            // Python: division by zero raises ZeroDivisionError
            return Err(OdooError::internal("division by zero: amount_total is 0"));
        }
        let percentage_paid = (payment_term_line.get("amount_residual_currency").await?.to_f64().unwrap_or(0.0)
            / amount_total)
            .abs();
        if tax_lines_needed {
            // Compute the tax amounts.
            let tax_results = call_value(
                account_tax
                    .call("_prepare_tax_lines", &[base_lines.clone(), rec_ids_value(&company)?], &Object::new())
                    .await?,
            );
            let tax_lines_to_add = tax_results
                .get("tax_lines_to_add")
                .cloned()
                .unwrap_or(Value::Bool(false));
            if let Some(entries) = tax_lines_to_add.as_slice() {
                for tax_line_vals in entries {
                    let tax_rep_id = tax_line_vals
                        .get("tax_repartition_line_id")
                        .and_then(Value::as_i64);
                    let tax_amount_without_epd = match tax_rep_id {
                        Some(tax_rep_id) => tax_amounts.get(&tax_rep_id.to_string()).cloned(),
                        None => None,
                    };
                    if tax_amount_without_epd.as_ref().map(Value::is_truthy) == Some(true) {
                        let tax_amount_without_epd = tax_amount_without_epd
                            .and_then(|v| v.as_object().cloned())
                            .ok_or_else(|| OdooError::internal("tax_amounts entries must be dicts"))?;
                        let mut merged = tax_line_vals
                            .as_object()
                            .cloned()
                            .ok_or_else(|| OdooError::internal("tax line values must be dicts"))?;
                        let amount_currency = tax_line_vals
                            .get("amount_currency")
                            .and_then(Value::as_f64)
                            .ok_or_else(|| OdooError::internal("amount_currency must be a float"))?
                            - tax_amount_without_epd
                                .get("amount_currency")
                                .and_then(Value::as_f64)
                                .unwrap_or(0.0);
                        merged.insert("amount_currency".to_string(), Value::from(amount_currency));
                        let balance = tax_line_vals
                            .get("balance")
                            .and_then(Value::as_f64)
                            .ok_or_else(|| OdooError::internal("balance must be a float"))?
                            - tax_amount_without_epd.get("balance").and_then(Value::as_f64).unwrap_or(0.0);
                        merged.insert("balance".to_string(), Value::from(balance));
                        merged.insert(
                            "analytic_distribution".to_string(),
                            tax_amount_without_epd
                                .get("analytic_distribution")
                                .cloned()
                                .unwrap_or(Value::Bool(false)),
                        );
                        let key = tax_rep_id
                            .map(|id| id.to_string())
                            .ok_or_else(|| OdooError::internal("tax_repartition_line_id must be an id"))?;
                        resulting_delta_tax_details.insert(key, Value::Object(merged));
                    }
                }
            }

            // Multiply the amount by the percentage
            let delta_tax_details: Vec<Value> = resulting_delta_tax_details
                .values()
                .cloned()
                .collect();
            for tax_line_vals in delta_tax_details {
                let tax_rep_id = tax_line_vals
                    .get("tax_repartition_line_id")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| OdooError::internal("tax_repartition_line_id must be an id"))?;
                let tax_rep = recs.model("account.tax.repartition.line").browse(vec![Id::Db(tax_rep_id)]);
                let tax = tax_rep.recs("tax_id").await?;
                let grouping_dict = vals! {
                    "account_id": tax_line_vals.get("account_id").cloned().unwrap_or(Value::Bool(false)),
                    "partner_id": tax_line_vals.get("partner_id").cloned().unwrap_or(Value::Bool(false)),
                    "currency_id": tax_line_vals.get("currency_id").cloned().unwrap_or(Value::Bool(false)),
                    "analytic_distribution": tax_line_vals.get("analytic_distribution").cloned().unwrap_or(Value::Bool(false)),
                    "tax_repartition_line_id": tax_rep.get("id").await?,
                    "tax_ids": tax_line_vals.get("tax_ids").cloned().unwrap_or(Value::Bool(false)),
                    "tax_tag_ids": tax_line_vals.get("tax_tag_ids").cloned().unwrap_or(Value::Bool(false)),
                    "group_tax_id": tax_line_vals.get("group_tax_id").cloned().unwrap_or(Value::Bool(false)),
                };
                let rounded_amount_currency = call_value(
                    payment_term_line
                        .recs("currency_id")
                        .await?
                        .call(
                            "round",
                            &[Value::from(
                                tax_line_vals.get("amount_currency").and_then(Value::as_f64).unwrap_or(0.0)
                                    * percentage_paid,
                            )],
                            &Object::new(),
                        )
                        .await?,
                );
                let rounded_balance = call_value(
                    payment_term_line
                        .recs("company_currency_id")
                        .await?
                        .call(
                            "round",
                            &[Value::from(
                                tax_line_vals.get("balance").and_then(Value::as_f64).unwrap_or(0.0) * percentage_paid,
                            )],
                            &Object::new(),
                        )
                        .await?,
                );
                let entry = v!({
                    "name": Value::from(format!("Early Payment Discount ({})", tax.get("name").await?)),
                    "amount_currency": rounded_amount_currency,
                    "balance": rounded_balance,
                });
                let tax_lines_inner = inner(&mut res, "tax_lines")?;
                let ptl_entry = tax_lines_inner
                    .entry(ptl_key.clone())
                    .or_insert_with(|| Value::Object(Object::new()))
                    .clone();
                let mut ptl_entry = ptl_entry
                    .as_object()
                    .cloned()
                    .ok_or_else(|| OdooError::internal("per-line entries must be dicts"))?;
                ptl_entry.insert(grouping_key(&grouping_dict), entry);
                let tax_lines_inner = inner(&mut res, "tax_lines")?;
                tax_lines_inner.insert(ptl_key.clone(), Value::Object(ptl_entry));
            }
        }

        {
            let base_details: Vec<(String, Value)> = bases_details
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();
            for (grouping_json, base_detail) in base_details {
                let rounded_amount_currency = call_value(
                    payment_term_line
                        .recs("currency_id")
                        .await?
                        .call(
                            "round",
                            &[Value::from(
                                base_detail.get("amount_currency").and_then(Value::as_f64).unwrap_or(0.0)
                                    * percentage_paid,
                            )],
                            &Object::new(),
                        )
                        .await?,
                );
                let rounded_balance = call_value(
                    payment_term_line
                        .recs("company_currency_id")
                        .await?
                        .call(
                            "round",
                            &[Value::from(
                                base_detail.get("balance").and_then(Value::as_f64).unwrap_or(0.0) * percentage_paid,
                            )],
                            &Object::new(),
                        )
                        .await?,
                );
                let entry = v!({
                    "name": v!("Early Payment Discount"),
                    "amount_currency": rounded_amount_currency,
                    "balance": rounded_balance,
                });
                let base_lines_inner = inner(&mut res, "base_lines")?;
                let ptl_entry = base_lines_inner
                    .entry(ptl_key.clone())
                    .or_insert_with(|| Value::Object(Object::new()))
                    .clone();
                let mut ptl_entry = ptl_entry
                    .as_object()
                    .cloned()
                    .ok_or_else(|| OdooError::internal("per-line entries must be dicts"))?;
                ptl_entry.insert(grouping_json, entry);
                let base_lines_inner = inner(&mut res, "base_lines")?;
                base_lines_inner.insert(ptl_key.clone(), Value::Object(ptl_entry));
            }
        }

        // Fix the rounding issue if any.
        let sum_of = |key: &str, field: &str| -> OdooResult<f64> {
            let inner_obj = res
                .get(key)
                .and_then(Value::as_object)
                .ok_or_else(|| OdooError::internal(format!("KeyError: {key:?}")))?;
            let ptl = inner_obj
                .get(&ptl_key)
                .and_then(Value::as_object)
                .ok_or_else(|| OdooError::internal("KeyError: payment_term_line"))?;
            let mut total = 0.0;
            for vals_obj in ptl.values() {
                total += vals_obj.get(field).and_then(Value::as_f64).unwrap_or(0.0);
            }
            Ok(total)
        };
        let delta_amount_currency = term_amount_currency
            - sum_of("base_lines", "amount_currency")?
            - sum_of("tax_lines", "amount_currency")?;
        let delta_balance = term_balance
            - sum_of("base_lines", "balance")?
            - sum_of("tax_lines", "balance")?;

        // biggest_base_line = max(list(...), key=lambda x: x['amount_currency'])
        let base_lines_inner = res
            .get("base_lines")
            .and_then(Value::as_object)
            .ok_or_else(|| OdooError::internal("KeyError: 'base_lines'"))?;
        let ptl_entry = base_lines_inner
            .get(&ptl_key)
            .and_then(Value::as_object)
            .ok_or_else(|| OdooError::internal("max() arg is an empty sequence"))?;
        let mut biggest_key: Option<String> = None;
        let mut biggest_amount = f64::NEG_INFINITY;
        for (key, vals_obj) in ptl_entry {
            let amount = vals_obj.get("amount_currency").and_then(Value::as_f64).unwrap_or(0.0);
            if amount > biggest_amount {
                biggest_amount = amount;
                biggest_key = Some(key.clone());
            }
        }
        let biggest_key =
            biggest_key.ok_or_else(|| OdooError::internal("max() arg is an empty sequence"))?;
        let base_lines_inner = res
            .get_mut("base_lines")
            .and_then(Value::as_object_mut)
            .ok_or_else(|| OdooError::internal("KeyError: 'base_lines'"))?;
        let ptl_entry = base_lines_inner
            .get_mut(&ptl_key)
            .and_then(Value::as_object_mut)
            .ok_or_else(|| OdooError::internal("KeyError: payment_term_line"))?;
        let biggest_base_line = ptl_entry
            .get_mut(&biggest_key)
            .and_then(Value::as_object_mut)
            .ok_or_else(|| OdooError::internal("biggest base line not found"))?;
        let current_amount = biggest_base_line
            .get("amount_currency")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        biggest_base_line.insert("amount_currency".to_string(), Value::from(current_amount + delta_amount_currency));
        let current_balance = biggest_base_line.get("balance").and_then(Value::as_f64).unwrap_or(0.0);
        biggest_base_line.insert("balance".to_string(), Value::from(current_balance + delta_balance));

        Ok(Ret::Value(Value::Object(res)))
    }
}

/// `inverse_tax_rep(tax_rep)` (account_move.py:5289): the repartition line of
/// the opposite document type.
async fn inverse_tax_rep(tax_rep: &Records) -> OdooResult<Records> {
    let tax = tax_rep.recs("tax_id").await?;
    let mut source = tax.recs("invoice_repartition_line_ids").await?;
    let mut target = tax.recs("refund_repartition_line_ids").await?;
    if tax_rep.get("document_type").await? == v!("refund") {
        std::mem::swap(&mut source, &mut target);
    }
    // target[list(source).index(tax_rep)]
    let rep_id = tax_rep.id()?;
    let mut index: Option<usize> = None;
    for (i, candidate) in source.ids().iter().enumerate() {
        if candidate == &rep_id {
            index = Some(i);
            break;
        }
    }
    let index = index.ok_or_else(|| OdooError::internal("tax repartition line not found in its source list"))?;
    target.at(index as i64)
}

/// The database id of a singleton recordset (`rec.id`).
fn id_of(recs: &Records) -> Option<i64> {
    recs.ids().first().and_then(Id::as_i64)
}

/// The ids of a recordset as a list value (`rec.ids` on the port side).
async fn ids_value_of(recs: &Records) -> OdooResult<Value> {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        ids.push(id.to_value());
    }
    Ok(Value::from_vec(ids))
}

/// `[(6, 0, ids)]` — `Command.set(ids)`.
fn set_command(ids: Value) -> Value {
    Value::from_vec(vec![Value::from_vec(vec![
        Value::Int(Command::Set.code()),
        v!(0),
        ids,
    ])])
}

/// `self.currency_id.round(amount)` through the dynamic dispatch.
///
/// `currency_field` selects the currency field of the move (`currency_id` or
/// `company_currency_id`).
async fn round_currency(recs: &Records, currency_field: &str, amount: f64) -> OdooResult<Value> {
    let currency = recs.recs(currency_field).await?;
    Ok(call_value(currency.call("round", &[Value::from(amount)], &Object::new()).await?))
}

/// `AccountTax._aggregate_base_lines_tax_details(base_lines,
/// grouping_function)` (account_move.py:5226 and account_move.py:5252): the
/// Python call passes a grouping *callable*, which cannot travel through a
/// dynamic call (contract §13); the port drives the aggregation helpers of
/// unit account-mdl-account_tax_3 with the [`Grouping`] variant standing for
/// it and returns Python's result shape: a list of
/// `[base_line, {grouping_key_json: values}]` pairs.
///
/// - account_move.py:5226 — `total_grouping_function` without
///   `filter_tax_values_to_apply`: `True` for every truthy tax_data
///   ([`Grouping::Global`]);
/// - account_move.py:5252 — `tax_details_grouping_function` without a
///   `grouping_key_generator`: the tax of the tax_data
///   ([`Grouping::TaxDetails`]).
async fn aggregate_base_lines_tax_details(
    account_tax: &Records,
    base_lines: &Value,
    grouping: crate::models::account_tax_3::aggregate::Grouping,
) -> OdooResult<Value> {
    let base_line_objects = base_lines
        .as_slice()
        .ok_or_else(|| {
            OdooError::internal("_aggregate_base_lines_tax_details expects a list of base lines")
        })?
        .iter()
        .map(Object::from_value)
        .collect::<OdooResult<Vec<_>>>()?;
    let pairs = crate::models::account_tax_3::aggregate::aggregate_base_lines_tax_details(
        account_tax,
        &base_line_objects,
        grouping,
    )
    .await?;
    Ok(crate::models::account_tax_3::aggregate::pairs_to_value(&pairs))
}

/// The Python grouping-key value of an aggregated-values entry, keyed in the
/// port by its canonical JSON.
fn parse_grouping_key(key: &str) -> OdooResult<Value> {
    let json: serde_json::Value = serde_json::from_str(key)
        .map_err(|e| OdooError::internal(format!("invalid grouping key {key:?}: {e}")))?;
    Ok(Value::from_json(json))
}

method! {
    /// `_get_invoice_counterpart_amls_for_early_payment_discount(self,
    /// aml_values_list, open_balance)` — `@api.model`
    /// (account_move.py:5450): helper to get the values to create the
    /// counterpart journal items on the register payment wizard and the bank
    /// reconciliation widget in case of an early payment discount by taking
    /// care of the payment term lines we are matching and the exchange
    /// difference in case of multi-currencies.
    ///
    /// :param aml_values_list: A list of dictionaries containing:
    ///     * aml:              The payment term line we match.
    ///     * amount_currency:  The matched amount_currency for this line.
    ///     * balance:          The matched balance for this line (could be
    ///                         different in case of multi-currencies).
    /// :param open_balance:    The current open balance to be covered by the
    ///                         early payment discount.
    ///
    /// Python puts the `aml` records in the dicts; the port takes their ids
    /// (contract §14) and keys the per-invoice results by the canonical JSON
    /// of the record ids.
    pub async fn _get_invoice_counterpart_amls_for_early_payment_discount(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let aml_values_list: Value = p.get("aml_values_list", Value::Bool(false))?;
        let mut open_balance: f64 = p.get("open_balance", 0.0)?;
        p.done()?;
        let aml_model = recs.model("account.move.line");
        let mut res = vals! {
            "base_lines": v!({}),
            "tax_lines": v!({}),
            "term_lines": v!({}),
            "exchange_lines": v!({}),
        };
        // res_per_invoice keyed by the invoice ids (Python: by the records)
        let mut res_per_invoice: Object = Object::new();
        let items = aml_values_list.as_slice().map(|items| items.to_vec()).unwrap_or_default();
        for aml_values in &items {
            let aml_values = aml_values
                .as_object()
                .cloned()
                .ok_or_else(|| OdooError::internal("aml_values entries must be dicts"))?;
            let aml = aml_model.browse(ids_of_value(
                aml_values.get("aml").unwrap_or(&Value::Bool(false)),
            ));
            let invoice = aml.recs("move_id").await?;
            let invoice_key = dumps_sorted_ascii(&rec_ids_value(&invoice)?);
            if !res_per_invoice.contains_key(&invoice_key) {
                let per_invoice = call_value(
                    invoice
                        .call(
                            "_get_invoice_counterpart_amls_for_early_payment_discount_per_payment_term_line",
                            &[],
                            &Object::new(),
                        )
                        .await?,
                );
                res_per_invoice.insert(invoice_key.clone(), per_invoice);
            }
            let per_invoice = res_per_invoice
                .get(&invoice_key)
                .cloned()
                .ok_or_else(|| OdooError::internal("KeyError: invoice"))?;
            // Python indexes res_per_invoice[invoice][key][aml]; the port keys
            // the per-payment-term-line entries by the aml ids
            let aml_key = dumps_sorted_ascii(&rec_ids_value(&aml)?);
            for key in ["base_lines", "tax_lines", "term_lines"] {
                let key = key.to_string();
                let ptl_entries = per_invoice
                    .get(&key)
                    .and_then(Value::as_object)
                    .ok_or_else(|| OdooError::internal(format!("KeyError: {key:?}")))?;
                let entries = ptl_entries
                    .get(&aml_key)
                    .and_then(Value::as_object)
                    .cloned()
                    .ok_or_else(|| OdooError::internal(format!("KeyError: {aml_key}")))?;
                for (grouping_json, vals) in entries {
                    let vals = vals
                        .as_object()
                        .cloned()
                        .ok_or_else(|| OdooError::internal("counterpart entries must be dicts"))?;
                    let res_key = res
                        .get_mut(&key)
                        .and_then(Value::as_object_mut)
                        .ok_or_else(|| OdooError::internal(format!("KeyError: {key:?}")))?;
                    // line_vals = res[key].setdefault(grouping_dict,
                    //     {**vals, 'amount_currency': 0.0, 'balance': 0.0})
                    let line_vals = res_key
                        .entry(grouping_json.clone())
                        .or_insert_with(|| {
                            let mut merged = vals.clone();
                            merged.insert("amount_currency".to_string(), v!(0.0));
                            merged.insert("balance".to_string(), v!(0.0));
                            Value::Object(merged)
                        })
                        .clone();
                    let mut line_vals = line_vals
                        .as_object()
                        .cloned()
                        .ok_or_else(|| OdooError::internal("counterpart entries must be dicts"))?;
                    let amount_currency = line_vals
                        .get("amount_currency")
                        .and_then(Value::as_f64)
                        .ok_or_else(|| OdooError::internal("amount_currency must be a float"))?
                        + vals.get("amount_currency").and_then(Value::as_f64).unwrap_or(0.0);
                    line_vals.insert("amount_currency".to_string(), Value::from(amount_currency));
                    let balance = line_vals
                        .get("balance")
                        .and_then(Value::as_f64)
                        .ok_or_else(|| OdooError::internal("balance must be a float"))?
                        + vals.get("balance").and_then(Value::as_f64).unwrap_or(0.0);
                    line_vals.insert("balance".to_string(), Value::from(balance));
                    let res_key = res
                        .get_mut(&key)
                        .and_then(Value::as_object_mut)
                        .ok_or_else(|| OdooError::internal(format!("KeyError: {key:?}")))?;
                    res_key.insert(grouping_json, Value::Object(line_vals));

                    // Track the balance to handle the exchange difference.
                    open_balance -= vals.get("balance").and_then(Value::as_f64).unwrap_or(0.0);
                }
            }
        }

        let company_currency = aml_first(&items, &aml_model)
            .await?
            .ok_or_else(|| OdooError::internal("aml_values_list is empty"))?
            .recs("company_currency_id")
            .await?;
        let exchange_diff_sign = call_value(
            company_currency
                .call("compare_amounts", &[Value::from(open_balance), v!(0.0)], &Object::new())
                .await?,
        )
        .to_f64()
        .unwrap_or(0.0);
        if exchange_diff_sign != 0.0 {
            let aml = aml_first(&items, &aml_model)
                .await?
                .ok_or_else(|| OdooError::internal("aml_values_list is empty"))?;
            let exchange_line_account = if exchange_diff_sign > 0.0 {
                aml.recs("company_id").await?.recs("expense_currency_exchange_account_id").await?
            } else {
                aml.recs("company_id").await?.recs("income_currency_exchange_account_id").await?
            };
            let grouping_dict = vals! {
                "account_id": exchange_line_account.get("id").await?,
                "currency_id": aml.recs("currency_id").await?.get("id").await?,
                "partner_id": aml.recs("partner_id").await?.get("id").await?,
            };
            let mut line_vals = grouping_dict.clone();
            line_vals.insert("name".to_string(), v!("Early Payment Discount (Exchange Difference)"));
            line_vals.insert("amount_currency".to_string(), v!(0.0));
            line_vals.insert("balance".to_string(), v!(0.0));
            let exchange_lines = res
                .get_mut("exchange_lines")
                .and_then(Value::as_object_mut)
                .ok_or_else(|| OdooError::internal("KeyError: 'exchange_lines'"))?;
            // line_vals = res['exchange_lines'].setdefault(frozendict(grouping_dict),
            //     {**grouping_dict, 'name': ..., 'amount_currency': 0.0, 'balance': 0.0})
            let existing = exchange_lines
                .entry(grouping_key(&grouping_dict))
                .or_insert_with(|| Value::Object(line_vals))
                .clone();
            let mut existing = existing
                .as_object()
                .cloned()
                .ok_or_else(|| OdooError::internal("exchange line values must be dicts"))?;
            let balance = existing
                .get("balance")
                .and_then(Value::as_f64)
                .ok_or_else(|| OdooError::internal("balance must be a float"))?
                + open_balance;
            existing.insert("balance".to_string(), Value::from(balance));
            let exchange_lines = res
                .get_mut("exchange_lines")
                .and_then(Value::as_object_mut)
                .ok_or_else(|| OdooError::internal("KeyError: 'exchange_lines'"))?;
            exchange_lines.insert(grouping_key(&grouping_dict), Value::Object(existing));
        }

        // {key: [{**grouping_dict, **vals} for grouping_dict, vals in
        //        mapping.items()] for key, mapping in res.items()}
        let mut final_res = Object::new();
        for (key, mapping) in &res {
            let mapping = mapping
                .as_object()
                .cloned()
                .ok_or_else(|| OdooError::internal("result entries must be dicts"))?;
            let mut rows = Vec::with_capacity(mapping.len());
            for (grouping_json, vals) in mapping {
                let mut row = parse_grouping_key(&grouping_json)?
                    .as_object()
                    .cloned()
                    .ok_or_else(|| OdooError::internal("grouping keys must be objects"))?;
                if let Some(vals) = vals.as_object() {
                    for (k, v) in vals {
                        row.insert(k.clone(), v.clone());
                    }
                }
                rows.push(Value::Object(row));
            }
            final_res.insert(key.clone(), Value::from_vec(rows));
        }
        Ok(Ret::Value(Value::Object(final_res)))
    }
}

/// The first aml of `aml_values_list` (Python reads `aml` after the loop).
async fn aml_first(items: &[Value], aml_model: &Records) -> OdooResult<Option<Records>> {
    let Some(first) = items.first() else {
        return Ok(None);
    };
    let aml_id = first
        .as_object()
        .and_then(|values| values.get("aml").cloned())
        .unwrap_or(Value::Bool(false));
    let aml = aml_model.browse(ids_of_value(&aml_id));
    Ok(Some(aml))
}

method! {
    /// `_affect_tax_report(self)` (account_move.py:5527).
    pub async fn _affect_tax_report(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // any(line._affect_tax_report() for line in (self.line_ids | self.invoice_line_ids))
        let line_ids = recs.recs("line_ids").await?;
        let invoice_line_ids = recs.recs("invoice_line_ids").await?;
        let lines = line_ids.union_one(&invoice_line_ids)?;
        for line in lines.iter() {
            let affects = call_value(line.call("_affect_tax_report", &[], &Object::new()).await?);
            if affects.is_truthy() {
                return Ok(Ret::Value(Value::Bool(true)));
            }
        }
        Ok(Ret::Value(Value::Bool(false)))
    }
}
