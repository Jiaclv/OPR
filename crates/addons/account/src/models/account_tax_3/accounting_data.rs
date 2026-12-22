//! The repartition-line data of `account.tax`
//! (`odoo/addons/account/models/account_tax.py` lines 2406-2553):
//! `_add_accounting_data_to_base_line_tax_details` and
//! `_add_accounting_data_in_base_lines_tax_details` — add all informations
//! about repartition lines to `base_line['tax_details']['taxes_data']`.
//!
//! Python mutates the base line dict in place; the port returns the updated
//! base line(s) (the dynamic-call contract of the account.tax units — the
//! Python methods here return `None`).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::grouping_keys::{prepare_base_line_grouping_key, prepare_base_line_tax_repartition_grouping_key};
use super::rounding::distribute_delta_amount_smoothly;
use super::{
    call_value, currency_decimal_places, currency_round, f64_of, ids_list_value, ids_of_value, int_ids_of_value,
    req_f64, req_object, req_value, taxes_data_mut,
};

method! {
    /// `_add_accounting_data_to_base_line_tax_details(self, base_line,
    /// company, include_caba_tags=False)` — `@api.model`
    /// (account_tax.py:2407). [!] Only added python-side.
    ///
    /// Considering a single tax_data, this method adds 'tax_reps_data', being
    /// a list of python dictionaries containing:
    ///     tax_rep:                The account.tax.repartition.line record.
    ///     tax_amount_currency:    The tax amount expressed in foreign currency.
    ///     tax_amount:             The tax amount expressed in local currency.
    ///     account:                The accounting account record to consider
    ///                             for this tax repartition line.
    ///     taxes:                  The taxes to be set on the tax line if the
    ///                             tax affects the base of subsequent taxes.
    ///     tax_tags:               The tags for the tax report.
    ///     grouping_key:           The grouping key used to generate this tax
    ///                             line.
    ///
    /// This method also adds 'tax_tag_ids' to the base line containing the
    /// tags for the tax report.
    ///
    /// :return: The updated base line (Python mutates it in place).
    pub async fn _add_accounting_data_to_base_line_tax_details(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let base_line: Value = p.get("base_line", Value::Bool(false))?;
        let company_value: Value = p.get("company", Value::Bool(false))?;
        let include_caba_tags: bool = p.get("include_caba_tags", false)?;
        p.done()?;
        let company = recs.model("res.company").browse(ids_of_value(&company_value));
        let mut line = req_object(&base_line, "base_line")?.clone();
        add_accounting_data_to_base_line_tax_details(recs, &mut line, &company, include_caba_tags).await?;
        Ok(Ret::Value(Value::Object(line)))
    }
}

/// The body of `_add_accounting_data_to_base_line_tax_details`, mutating the
/// base line dict.
pub(super) async fn add_accounting_data_to_base_line_tax_details(
    recs: &Records,
    base_line: &mut Object,
    company: &Records,
    include_caba_tags: bool,
) -> OdooResult<()> {
    let is_refund = req_value(base_line, "is_refund")?.is_truthy();
    let currency_value = req_value(base_line, "currency_id")?.clone();
    let currency = super::currency_recs(recs, &currency_value);
    let product_value = req_value(base_line, "product_id")?.clone();
    let product = recs.model("product.product").browse(ids_of_value(&product_value));
    let company_currency = company.recs("currency_id").await?;
    let repartition_lines_field = if is_refund {
        "refund_repartition_line_ids"
    } else {
        "invoice_repartition_line_ids"
    };
    let use_raw_base_lines = recs
        .env()
        .context()
        .get("compute_all_use_raw_base_lines")
        .map(Value::is_truthy)
        .unwrap_or(false);

    // Take the taxes data out (the base line is mutated while they are
    // processed).
    let taxes_data_value = std::mem::replace(taxes_data_mut(base_line)?, Vec::new());
    let mut taxes_data: Vec<Object> = taxes_data_value
        .iter()
        .map(|item| req_object(item, "taxes_data entry").cloned())
        .collect::<OdooResult<Vec<Object>>>()?;

    // Tags on the base line.
    let mut tax_tag_ids = Value::Bool(false); // self.env['account.account.tag']
    let mut product_tags = Value::Bool(false);
    if !product.is_empty() {
        // Python also builds a `countries` set here that it never reads
        // again (dead local); the port drops it.
        let tags = product.sudo(true).recs("account_tag_ids").await?;
        product_tags = super::ids_value(&tags);
        super::union_ids_values(&mut tax_tag_ids, &product_tags);
    }

    let tax_model = recs.model("account.tax");
    let rep_line_model = recs.model("account.tax.repartition.line");
    for tax_data in taxes_data.iter_mut() {
        let tax = tax_model.browse(ids_of_value(req_value(tax_data, "tax")?));
        let is_reverse_charge = req_value(tax_data, "is_reverse_charge")?.is_truthy();

        // Tags on the base line.
        let tax_exigibility = tax.get("tax_exigibility").await?.to_string();
        if !is_reverse_charge && (include_caba_tags || tax_exigibility == "on_invoice") {
            let tags = tag_ids_of(repartition_lines_field, &tax, "base").await?;
            super::union_ids_values(&mut tax_tag_ids, &tags);
        }

        // Compute repartition lines amounts.
        let tax_reps = tax_reps_with_factor_sign(repartition_lines_field, &tax, is_reverse_charge).await?;
        let tax_rep_sign: f64 = if is_reverse_charge { -1.0 } else { 1.0 };

        let mut total_tax_rep_amounts_currency = 0.0;
        let mut total_tax_rep_amounts = 0.0;
        let mut tax_reps_data: Vec<Object> = Vec::new();
        for tax_rep in tax_reps.iter() {
            let mut tax_amount_currency = opt_f64_of(tax_data, "tax_amount_currency")?;
            if use_raw_base_lines {
                tax_amount_currency = opt_f64_of(tax_data, "raw_tax_amount_currency")?;
            }
            let tax_amount_currency = tax_amount_currency.ok_or_else(|| {
                OdooError::internal(
                    "TypeError: unsupported operand type(s) for *: 'NoneType' and 'float' (tax_data['tax_amount_currency'])",
                )
            })?;
            let tax_rep_factor = tax_rep.get("factor").await?.to_f64().unwrap_or(0.0);
            let rounded_currency = currency_round(&currency, tax_amount_currency * tax_rep_factor * tax_rep_sign).await?;
            let tax_amount = req_f64(tax_data, "tax_amount")?;
            let rounded_amount = currency_round(&company_currency, tax_amount * tax_rep_factor * tax_rep_sign).await?;
            // `tax_rep._get_aml_target_tax_account(force_caba_exigibility=include_caba_tags)`
            // or `base_line['account_id']`
            let account = call_value(
                tax_rep
                    .call(
                        "_get_aml_target_tax_account",
                        &[],
                        &vals! {"force_caba_exigibility": Value::from(include_caba_tags)},
                    )
                    .await?,
            );
            let account = if account.is_truthy() {
                account
            } else {
                req_value(base_line, "account_id")?.clone()
            };
            let rep_data = vals! {
                "tax_rep": super::rec_ids_value(&tax_rep)?,
                "tax_amount_currency": Value::from(rounded_currency),
                "tax_amount": Value::from(rounded_amount),
                "account": account,
            };
            total_tax_rep_amounts_currency += rounded_currency;
            total_tax_rep_amounts += rounded_amount;
            tax_reps_data.push(rep_data);
        }
        // `tax_data['tax_reps_data'] = []` then the per-rep appends; nothing
        // reads it before the delta distribution, the port stores it once,
        // after the loop
        // Distribute the delta on the repartition lines: Python sorts a list
        // of the same dicts (`sorted_tax_reps_data`), the port sorts indexes.
        let mut sorted_indexes: Vec<usize> = (0..tax_reps_data.len()).collect();
        sorted_indexes.sort_by(|a, b| {
            let a_currency = req_f64(&tax_reps_data[*a], "tax_amount_currency").unwrap_or(0.0);
            let a_amount = req_f64(&tax_reps_data[*a], "tax_amount").unwrap_or(0.0);
            let b_currency = req_f64(&tax_reps_data[*b], "tax_amount_currency").unwrap_or(0.0);
            let b_amount = req_f64(&tax_reps_data[*b], "tax_amount").unwrap_or(0.0);
            b_currency
                .abs()
                .partial_cmp(&a_currency.abs())
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(b_amount.abs().partial_cmp(&a_amount.abs()).unwrap_or(std::cmp::Ordering::Equal))
        });
        for (delta_suffix, delta_currency) in [("_currency", currency.clone()), ("", company_currency.clone())] {
            let field = format!("tax_amount{delta_suffix}");
            let mut tax_amount = opt_f64_of(tax_data, &field)?;
            if use_raw_base_lines {
                tax_amount = opt_f64_of(tax_data, &format!("raw_{field}"))?;
            }
            let tax_amount = tax_amount.ok_or_else(|| {
                OdooError::internal(
                    "TypeError: unsupported operand type(s) for -: 'NoneType' and 'float' (tax_data['tax_amount'])",
                )
            })?;
            // `total_tax_rep_amounts[field]`
            let total = if field == "tax_amount_currency" {
                total_tax_rep_amounts_currency
            } else {
                total_tax_rep_amounts
            };
            let delta_amount = tax_amount - total;
            let mut factors = Vec::with_capacity(sorted_indexes.len());
            for index in &sorted_indexes {
                factors.push(req_f64(&tax_reps_data[*index], &field)?);
            }
            let amounts_to_distribute = distribute_delta_amount_smoothly(
                currency_decimal_places(&delta_currency).await?,
                delta_amount,
                &factors,
                false,
            )?;
            for (index, amount_to_distribute) in sorted_indexes.iter().zip(amounts_to_distribute) {
                let rep_data = &mut tax_reps_data[*index];
                let current = req_f64(rep_data, &field)?;
                rep_data.insert(field.clone(), Value::from(current + amount_to_distribute));
            }
        }
        tax_data.insert("tax_reps_data".to_string(), objects_value(&tax_reps_data));
    }

    // Write the taxes data back before the next loop (which reads the base
    // line through the grouping-key helpers).
    super::set_taxes_data(base_line, &taxes_data)?;
    *base_line
        .get_mut("tax_tag_ids")
        .ok_or_else(|| OdooError::internal("KeyError: base_line['tax_tag_ids']"))? = tax_tag_ids.clone();

    // The subsequent taxes/tags, in the reversed order of the taxes data
    // (Python: `defaultdict(lambda: self.env['account.account.tag'])`, keyed
    // by the tax records — the port keys by the canonical JSON of the ids).
    let mut subsequent_tags_per_tax: super::OrderedMap<(Value, Value)> = super::OrderedMap::new();
    for tax_data in taxes_data.iter_mut().rev() {
        let tax_value = req_value(tax_data, "tax")?.clone();
        let tax = tax_model.browse(ids_of_value(&tax_value));
        let tax_exigibility = tax.get("tax_exigibility").await?.to_string();
        let include_tags = include_caba_tags || tax_exigibility == "on_invoice";
        let tax_include_base_amount = tax.get("include_base_amount").await?.is_truthy();

        let reps_data_count = tax_data
            .get("tax_reps_data")
            .and_then(Value::as_slice)
            .map(|items| items.len())
            .unwrap_or(0);
        for rep_index in 0..reps_data_count {
            // The repartition data as a value (mutated after the async reads).
            let mut rep_data = req_object(rep_data_at(tax_data, rep_index)?, "tax_reps_data entry")?.clone();
            let tax_rep = rep_line_model.browse(ids_of_value(req_value(&rep_data, "tax_rep")?));

            // Compute subsequent taxes/tags.
            let taxes = req_value(tax_data, "taxes")?.clone();
            let mut tax_tags = product_tags.clone();
            if include_tags {
                let tags = tax_rep.get("tag_ids").await?;
                super::union_ids_values(&mut tax_tags, &tags);
            }
            if tax_include_base_amount {
                for (_, (other_tax, tags)) in subsequent_tags_per_tax.iter() {
                    // `if tax != other_tax`
                    if !tax_value.py_eq(other_tax) {
                        super::union_ids_values(&mut tax_tags, tags);
                    }
                }
            }

            // Add the accounting grouping_key to create the tax lines.
            let base_line_grouping_key = prepare_base_line_grouping_key(recs, base_line).await?;
            let grouping_key = prepare_base_line_tax_repartition_grouping_key(
                recs,
                base_line,
                &base_line_grouping_key,
                tax_data,
                &rep_data,
            )
            .await?;
            rep_data.insert("taxes".to_string(), taxes);
            rep_data.insert("tax_tags".to_string(), tax_tags);
            rep_data.insert("grouping_key".to_string(), Value::Object(grouping_key));
            *rep_data_at_mut(tax_data, rep_index)? = Value::Object(rep_data);
        }

        if tax.get("is_base_affected").await?.is_truthy() && include_tags {
            let tags = tag_ids_of(repartition_lines_field, &tax, "base").await?;
            let entry = subsequent_tags_per_tax.entry_or_insert(
                super::dumps_sorted_ascii(&tax_value),
                (tax_value.clone(), Value::Bool(false)),
            );
            super::union_ids_values(&mut entry.1, &tags);
        }
    }

    // Write the final taxes data back (with the tax_reps_data filled).
    super::set_taxes_data(base_line, &taxes_data)?;
    *base_line
        .get_mut("tax_tag_ids")
        .ok_or_else(|| OdooError::internal("KeyError: base_line['tax_tag_ids']"))? = tax_tag_ids;
    Ok(())
}

/// `tax_data['tax_reps_data'][rep_index]`.
fn rep_data_at<'a>(tax_data: &'a Object, rep_index: usize) -> OdooResult<&'a Value> {
    let reps = tax_data
        .get("tax_reps_data")
        .ok_or_else(|| OdooError::internal("KeyError: tax_data['tax_reps_data']"))?;
    reps.as_slice()
        .and_then(|items| items.get(rep_index))
        .ok_or_else(|| OdooError::internal(format!("IndexError: tax_reps_data[{rep_index}]")))
}

/// The mutable counterpart of [`rep_data_at`].
fn rep_data_at_mut<'a>(tax_data: &'a mut Object, rep_index: usize) -> OdooResult<&'a mut Value> {
    let reps = tax_data
        .get_mut("tax_reps_data")
        .ok_or_else(|| OdooError::internal("KeyError: tax_data['tax_reps_data']"))?;
    reps.as_array_mut()
        .and_then(|items| items.get_mut(rep_index))
        .ok_or_else(|| OdooError::internal(format!("IndexError: tax_reps_data[{rep_index}]")))
}

/// A list of dicts as a `Value`.
fn objects_value(objects: &[Object]) -> Value {
    Value::from_vec(objects.iter().map(|object| Value::Object(object.clone())).collect::<Vec<_>>())
}

/// `tax[field].filtered(lambda x: x.repartition_type == repartition_type).tag_ids`
/// — the union of the tags of the matching repartition lines (a many2many
/// read on a recordset gives the union, like Python).
async fn tag_ids_of(repartition_lines_field: &str, tax: &Records, repartition_type: &str) -> OdooResult<Value> {
    let reps = tax.recs(repartition_lines_field).await?;
    // the `filtered` predicate must own its captures (an HRTB over the
    // record lifetime), so the repartition type travels as a clone
    let repartition_type = repartition_type.to_string();
    let filtered = reps
        .filtered(move |rep| {
            let repartition_type = repartition_type.clone();
            Box::pin(async move { Ok(rep.get("repartition_type").await? == Value::from(repartition_type)) })
        })
        .await?;
    let tag_values = filtered.mapped("tag_ids").await?;
    let mut ids: Vec<i64> = Vec::new();
    for tag_value in tag_values {
        for id in int_ids_of_value(&tag_value) {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    Ok(ids_list_value(&ids))
}

/// `tax[field].filtered(lambda x: x.repartition_type == 'tax'
/// and x.factor < 0.0 / >= 0.0)`.
async fn tax_reps_with_factor_sign(repartition_lines_field: &str, tax: &Records, is_reverse_charge: bool) -> OdooResult<Records> {
    let reps = tax.recs(repartition_lines_field).await?;
    reps.filtered(move |rep| {
        Box::pin(async move {
            let factor = rep.get("factor").await?.to_f64().unwrap_or(0.0);
            Ok(rep.get("repartition_type").await? == v!("tax")
                && if is_reverse_charge { factor < 0.0 } else { factor >= 0.0 })
        })
    })
    .await
}

/// `dict.get(key)` as an optional float.
fn opt_f64_of(object: &Object, key: &str) -> OdooResult<Option<f64>> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => Ok(Some(f64_of(value, key)?)),
    }
}

method! {
    /// `_add_accounting_data_in_base_lines_tax_details(self, base_lines,
    /// company, include_caba_tags=False)` — `@api.model`
    /// (account_tax.py:2543). [!] Only added python-side.
    ///
    /// :return: The updated base lines (Python mutates them in place).
    pub async fn _add_accounting_data_in_base_lines_tax_details(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let base_lines: Value = p.get("base_lines", Value::Bool(false))?;
        let company_value: Value = p.get("company", Value::Bool(false))?;
        let include_caba_tags: bool = p.get("include_caba_tags", false)?;
        p.done()?;
        let company = recs.model("res.company").browse(ids_of_value(&company_value));
        let mut lines = base_lines.as_slice().map(|items| items.to_vec()).unwrap_or_default();
        for base_line in lines.iter_mut() {
            let mut line = req_object(base_line, "base_lines entry")?.clone();
            add_accounting_data_to_base_line_tax_details(recs, &mut line, &company, include_caba_tags).await?;
            *base_line = Value::Object(line);
        }
        Ok(Ret::Value(Value::from_vec(lines)))
    }
}
