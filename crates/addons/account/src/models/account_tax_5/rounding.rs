//! The gross-total / discount / tax-amount rounding helpers of
//! `odoo/addons/account/models/account_tax.py` lines 4542-4887 (unit
//! account-mdl-account_tax_5): `_get_price_unit_without_tax`,
//! `_get_discount_amount_without_tax`,
//! `_add_and_round_raw_gross_total_excluded_and_discount`,
//! `_round_raw_gross_total_excluded_and_discount` and `_round_raw_tax_amounts`.
//!
//! They close the "HELPERS IN BOTH PYTHON/JAVASCRIPT (account_tax.js)"
//! section of the file. The base lines and aggregated values are Python
//! dictionaries the port carries as `Value` objects; the Python methods
//! mutate them in place, the port returns the updated structures instead (see
//! the module documentation of `account_tax_5`). The aggregation steps call
//! unit account-mdl-account_tax_3 dynamically —
//! `_aggregate_base_lines_tax_details` takes a grouping *callable*, which
//! cannot travel through a dynamic call, so that call stays a `todo!()` in
//! its helper (see `aggregate_base_lines_tax_details` in the entry file).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};

use super::{
    add_to_base_line_tax_field, aggregate_base_lines_aggregated_values, aggregate_base_lines_tax_details,
    base_line_index_queues, call_value, currency_of, distribute_delta_amount_smoothly, dumps_sorted_ascii, f64_of,
    get_delta_amount_to_reach_target, is_zero_digits, pair_items, py_round3, req_f64, req_object, req_object_mut,
    round_digits, round_precision, tax_details_mut, tax_details_of,
};

method! {
    /// `_get_price_unit_without_tax(self, base_line, company,
    /// raw_gross_total_excluded, in_foreign_currency=True,
    /// precision_digits=None)` (account_tax.py:4542), `@api.model`: infer the
    /// gross price unit without tax from the base line.
    pub async fn _get_price_unit_without_tax(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let base_line: Value = p.get("base_line", Value::Bool(false))?;
        let company: Value = p.get("company", Value::Bool(false))?;
        let raw_gross_total_excluded: Value = p.get("raw_gross_total_excluded", Value::Bool(false))?;
        let in_foreign_currency: bool = p.get("in_foreign_currency", true)?;
        let precision_digits: Option<i64> = p.opt("precision_digits")?;
        p.done()?;
        let _ = company; // only part of the Python signature

        let base_line = req_object(&base_line, "base_line")?;
        let raw_gross_total_excluded = f64_of(&raw_gross_total_excluded, "raw_gross_total_excluded")?;

        // if (precision_digits and float_is_zero(raw_gross_total_excluded,
        //     precision_digits=precision_digits)) or not raw_gross_total_excluded:
        let is_zero = match precision_digits {
            Some(digits) if digits != 0 => is_zero_digits(raw_gross_total_excluded, digits)?,
            _ => false,
        };
        let raw_gross_price_unit = if is_zero || raw_gross_total_excluded == 0.0 {
            if in_foreign_currency {
                req_f64(base_line, "price_unit")?
            } else {
                let rate = req_f64(base_line, "rate")?;
                if rate != 0.0 {
                    req_f64(base_line, "price_unit")? / rate
                } else {
                    0.0
                }
            }
        } else {
            let quantity = req_f64(base_line, "quantity")?;
            if quantity == 0.0 {
                raw_gross_total_excluded
            } else {
                raw_gross_total_excluded / quantity
            }
        };

        let raw_gross_price_unit = match precision_digits {
            Some(digits) => round_digits(raw_gross_price_unit, digits)?,
            None => raw_gross_price_unit,
        };
        Ok(Ret::Value(Value::from(raw_gross_price_unit)))
    }
}

method! {
    /// `_get_discount_amount_without_tax(self, base_line, company,
    /// raw_gross_total_excluded, in_foreign_currency=True,
    /// precision_digits=None)` (account_tax.py:4573), `@api.model`: infer the
    /// discount amount without tax from the base line.
    pub async fn _get_discount_amount_without_tax(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let base_line: Value = p.get("base_line", Value::Bool(false))?;
        let company: Value = p.get("company", Value::Bool(false))?;
        let raw_gross_total_excluded: Value = p.get("raw_gross_total_excluded", Value::Bool(false))?;
        let in_foreign_currency: bool = p.get("in_foreign_currency", true)?;
        let precision_digits: Option<i64> = p.opt("precision_digits")?;
        p.done()?;
        let _ = company; // only part of the Python signature

        let suffix = if in_foreign_currency { "_currency" } else { "" };
        let base_line = req_object(&base_line, "base_line")?;
        let raw_total_excluded = req_f64(tax_details_of(base_line)?, &format!("raw_total_excluded{suffix}"))?;
        let mut raw_discount_amount = f64_of(&raw_gross_total_excluded, "raw_gross_total_excluded")? - raw_total_excluded;

        if let Some(digits) = precision_digits {
            raw_discount_amount = round_digits(raw_discount_amount, digits)?;
        }
        Ok(Ret::Value(Value::from(raw_discount_amount)))
    }
}

method! {
    /// `_add_and_round_raw_gross_total_excluded_and_discount(self, base_lines,
    /// company, precision_digits=6, apply_strict_tolerance=False,
    /// in_foreign_currency=True, account_discount_base_lines=False)`
    /// (account_tax.py:4592), `@api.model`: compute and add
    /// 'raw_gross_total_excluded[_currency]' /
    /// 'raw_gross_price_unit[_currency]' / 'raw_discount_amount[_currency]'
    /// to the tax details according 'precision_digits' /
    /// 'in_foreign_currency'.
    ///
    /// Python mutates the base lines in place and returns `None`; the port
    /// returns the updated base lines instead.
    pub async fn _add_and_round_raw_gross_total_excluded_and_discount(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let base_lines: Value = p.get("base_lines", Value::Bool(false))?;
        let company: Value = p.get("company", Value::Bool(false))?;
        let precision_digits: i64 = p.get("precision_digits", 6)?;
        let apply_strict_tolerance: bool = p.get("apply_strict_tolerance", false)?;
        let in_foreign_currency: bool = p.get("in_foreign_currency", true)?;
        let account_discount_base_lines: bool = p.get("account_discount_base_lines", false)?;
        p.done()?;

        let mut base_lines = base_lines;
        if base_lines.as_slice().map(|lines| lines.is_empty()).unwrap_or(true) {
            // `if not base_lines: return`
            return Ok(Ret::Value(base_lines));
        }
        let suffix = if in_foreign_currency { "_currency" } else { "" };
        let raw_field = format!("raw_total_excluded{suffix}");

        // suffix_currency = base_lines[0]['currency_id'] if in_foreign_currency else company.currency_id
        let suffix_currency_value = if in_foreign_currency {
            let first = base_lines
                .idx(0)
                .ok_or_else(|| OdooError::internal("KeyError: base_lines[0]"))?;
            req_object(first, "base_lines[0]")?
                .get("currency_id")
                .cloned()
                .ok_or_else(|| OdooError::internal("KeyError: base_lines[0]['currency_id']"))?
        } else {
            recs
                .model("res.company")
                .browse(super::ids_of_value(&company))
                .get("currency_id")
                .await?
        };
        let suffix_currency = currency_of(recs, &suffix_currency_value);

        // The per-line computation (account_tax.py:4624-4664).
        {
            let lines = base_lines
                .as_array_mut()
                .ok_or_else(|| OdooError::internal("base_lines must be a list"))?;
            for base_line in lines.iter_mut() {
                // The immutable reads first, Python's order and laziness.
                let base_line_obj = req_object(base_line, "base_line")?;
                let raw_total_excluded = req_f64(tax_details_of(base_line_obj)?, &raw_field)?;
                let mut global_discount_sum = 0.0;
                if account_discount_base_lines {
                    for discount_base_line in
                        base_line_obj.get("discount_base_lines").and_then(Value::as_slice).unwrap_or(&[])
                    {
                        let discount_tax_details =
                            tax_details_of(req_object(discount_base_line, "discount_base_line")?)?;
                        global_discount_sum += req_f64(discount_tax_details, &raw_field)?;
                    }
                }
                let discount = req_f64(base_line_obj, "discount")?;
                let discount_factor = 1.0 - (discount / 100.0);
                let raw_gross_total_excluded = if discount_factor != 0.0 {
                    (raw_total_excluded - global_discount_sum) / discount_factor
                } else if suffix == "_currency" {
                    req_f64(base_line_obj, "price_unit")? * req_f64(base_line_obj, "quantity")?
                } else {
                    let rate = req_f64(base_line_obj, "rate")?;
                    if rate != 0.0 {
                        req_f64(base_line_obj, "price_unit")? * req_f64(base_line_obj, "quantity")? / rate
                    } else {
                        0.0
                    }
                };

                // The writes (account_tax.py:4644-4664). The base line the
                // two `self._get_*_without_tax` calls read is cloned first:
                // the mutable borrow of the tax details must not hold while
                // the calls run.
                let base_line_for_calls = base_line.clone();
                let base_line_obj = req_object_mut(base_line, "base_line")?;
                let tax_details = tax_details_mut(base_line_obj)?;
                tax_details.insert(
                    format!("raw_gross_total_excluded{suffix}"),
                    Value::from(round_digits(raw_gross_total_excluded, precision_digits)?),
                );

                // Same as before but per unit (account_tax.py:4647-4654).
                let precision_digits_value = Value::from(precision_digits);
                let raw_gross_price_unit = call_value(
                    recs
                        .call(
                            "_get_price_unit_without_tax",
                            &[],
                            &vals! {
                                "base_line": base_line_for_calls.clone(),
                                "company": company.clone(),
                                "raw_gross_total_excluded": raw_gross_total_excluded,
                                "in_foreign_currency": in_foreign_currency,
                                "precision_digits": precision_digits_value.clone(),
                            },
                        )
                        .await?,
                );
                let raw_gross_price_unit = raw_gross_price_unit
                    .to_f64()
                    .ok_or_else(|| OdooError::internal("_get_price_unit_without_tax did not return a float"))?;
                tax_details.insert(format!("raw_gross_price_unit{suffix}"), Value::from(raw_gross_price_unit));

                // Compute the amount of the discount due to the 'discount'
                // value set on 'base_line' (account_tax.py:4657-4664).
                let raw_discount_amount = call_value(
                    recs
                        .call(
                            "_get_discount_amount_without_tax",
                            &[],
                            &vals! {
                                "base_line": base_line_for_calls,
                                "company": company.clone(),
                                "raw_gross_total_excluded": raw_gross_total_excluded,
                                "in_foreign_currency": in_foreign_currency,
                                "precision_digits": precision_digits_value,
                            },
                        )
                        .await?,
                );
                let raw_discount_amount = raw_discount_amount
                    .to_f64()
                    .ok_or_else(|| OdooError::internal("_get_discount_amount_without_tax did not return a float"))?;
                tax_details.insert(format!("raw_discount_amount{suffix}"), Value::from(raw_discount_amount));
            }
        }

        // Tolerance (account_tax.py:4667-4713).
        if !apply_strict_tolerance {
            return Ok(Ret::Value(base_lines));
        }

        let base_lines_aggregated_values = aggregate_base_lines_tax_details(recs, &base_lines).await?;
        let values_per_grouping_key = aggregate_base_lines_aggregated_values(recs, &base_lines_aggregated_values).await?;
        let values_per_grouping_key =
            req_object(&values_per_grouping_key, "values_per_grouping_key")?.clone();
        let mut expected_total_excluded = 0.0;
        for values in values_per_grouping_key.values() {
            expected_total_excluded += f64_of(values, &format!("total_excluded{suffix}"))?;
        }
        let mut raw_total_discount_amount = 0.0;
        let mut raw_total_gross_amount = 0.0;
        for values in values_per_grouping_key.values() {
            for base_line in base_lines_of_aggregated_values(values)? {
                let base_line = req_object(&base_line, "base_line")?;
                let tax_details = tax_details_of(base_line)?;
                raw_total_discount_amount += req_f64(tax_details, &format!("raw_discount_amount{suffix}"))?;
                raw_total_gross_amount += req_f64(tax_details, &format!("raw_gross_total_excluded{suffix}"))?;
            }
        }
        let total_discount_amount = super::currency_round(&suffix_currency, raw_total_discount_amount).await?;
        let expected_total_gross_amount = expected_total_excluded + total_discount_amount;

        let delta_raw_amount = get_delta_amount_to_reach_target(
            recs,
            expected_total_gross_amount,
            &suffix_currency_value,
            raw_total_gross_amount,
            precision_digits,
        )
        .await?;
        // target_factors = [{'factor': base_line['tax_details'][f'raw_total_excluded{suffix}'],
        //                    'base_line': base_line}, ...], in the aggregation order
        let mut target_factors: Vec<Value> = Vec::new();
        let mut factor_base_lines: Vec<Value> = Vec::new();
        for values in values_per_grouping_key.values() {
            for base_line in base_lines_of_aggregated_values(values)? {
                let factor = req_f64(tax_details_of(req_object(&base_line, "base_line")?)?, &format!("raw_total_excluded{suffix}"))?;
                target_factors.push(vals! {"factor": factor, "base_line": base_line.clone()}.into());
                factor_base_lines.push(base_line);
            }
        }
        let amounts_to_distribute =
            distribute_delta_amount_smoothly(recs, precision_digits, delta_raw_amount, Value::from_vec(target_factors))
                .await?;

        // The aggregation carries copies of the base lines; match each
        // mutated copy back to its position in the owned list by canonical
        // JSON, in encounter order (the Python order for this always-True
        // grouping: each base line occurs exactly once in it).
        let mut queues = {
            let lines = base_lines
                .as_array()
                .ok_or_else(|| OdooError::internal("base_lines must be a list"))?;
            base_line_index_queues(lines)
        };
        let lines = base_lines
            .as_array_mut()
            .ok_or_else(|| OdooError::internal("base_lines must be a list"))?;
        for (offset, amount_to_distribute) in amounts_to_distribute.iter().enumerate() {
            let queue = queues
                .get_mut(&dumps_sorted_ascii(&factor_base_lines[offset]))
                .ok_or_else(|| OdooError::internal("the aggregated base line is not part of base_lines"))?;
            let index = queue
                .pop_front()
                .ok_or_else(|| OdooError::internal("the aggregated base line occurs more often than it exists"))?;
            // Python: `base_line['tax_details'][f'raw_gross_total_excluded{suffix}'] += amount_to_distribute`
            add_to_base_line_tax_field(lines, index, &format!("raw_gross_total_excluded{suffix}"), *amount_to_distribute)?;
        }
        Ok(Ret::Value(base_lines))
    }
}

/// The `base_line` halves of the `(base_line, taxes_data)` pairs of an
/// aggregated-values entry (`values['base_line_x_taxes_data']`).
fn base_lines_of_aggregated_values(values: &Value) -> OdooResult<Vec<Value>> {
    let values = req_object(values, "aggregated values")?;
    let mut base_lines = Vec::new();
    for entry in values
        .get("base_line_x_taxes_data")
        .and_then(Value::as_slice)
        .unwrap_or(&[])
    {
        let pair = entry
            .as_slice()
            .filter(|pair| pair.len() == 2)
            .ok_or_else(|| OdooError::internal("base_line_x_taxes_data must hold (base_line, taxes_data) pairs"))?;
        base_lines.push(pair[0].clone());
    }
    Ok(base_lines)
}

method! {
    /// `_round_raw_gross_total_excluded_and_discount(self, base_lines,
    /// company, in_foreign_currency=True)` (account_tax.py:4716), `@api.model`.
    ///
    /// Python mutates the base lines in place and returns `None`; the port
    /// returns the updated base lines instead. The aggregation step in the
    /// middle needs the grouping-function convention of unit
    /// account-mdl-account_tax_3 (see the entry file).
    pub async fn _round_raw_gross_total_excluded_and_discount(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let base_lines: Value = p.get("base_lines", Value::Bool(false))?;
        let company: Value = p.get("company", Value::Bool(false))?;
        let in_foreign_currency: bool = p.get("in_foreign_currency", true)?;
        p.done()?;

        let mut base_lines = base_lines;
        if base_lines.as_slice().map(|lines| lines.is_empty()).unwrap_or(true) {
            // `if not base_lines: return`
            return Ok(Ret::Value(base_lines));
        }
        let suffix = if in_foreign_currency { "_currency" } else { "" };

        // suffix_currency = base_lines[0]['currency_id'] if in_foreign_currency else company.currency_id
        let suffix_currency_value = if in_foreign_currency {
            let first = base_lines
                .idx(0)
                .ok_or_else(|| OdooError::internal("KeyError: base_lines[0]"))?;
            req_object(first, "base_lines[0]")?
                .get("currency_id")
                .cloned()
                .ok_or_else(|| OdooError::internal("KeyError: base_lines[0]['currency_id']"))?
        } else {
            recs
                .model("res.company")
                .browse(super::ids_of_value(&company))
                .get("currency_id")
                .await?
        };
        let suffix_currency = currency_of(recs, &suffix_currency_value);
        let rounding = suffix_currency.get("rounding").await?;
        let rounding = rounding
            .to_f64()
            .ok_or_else(|| OdooError::internal("res.currency.rounding is not a float"))?;

        // Raw rounding (account_tax.py:4748-4765).
        let mut current_gross_total_excluded = 0.0;
        let mut current_discount_amount = 0.0;
        let mut current_raw_discount_amount = 0.0;
        {
            let lines = base_lines
                .as_array_mut()
                .ok_or_else(|| OdooError::internal("base_lines must be a list"))?;
            for base_line in lines.iter_mut() {
                let raw_gross_total_excluded =
                    req_f64(tax_details_of(req_object(base_line, "base_line")?)?, &format!("raw_gross_total_excluded{suffix}"))?;
                let gross_total_excluded = round_precision(raw_gross_total_excluded, rounding)?;
                let raw_discount_amount =
                    req_f64(tax_details_of(req_object(base_line, "base_line")?)?, &format!("raw_discount_amount{suffix}"))?;
                let discount_amount = round_precision(raw_discount_amount, rounding)?;
                let base_line_obj = req_object_mut(base_line, "base_line")?;
                let tax_details = tax_details_mut(base_line_obj)?;
                // tax_details[f'gross_total_excluded{suffix}'] = float_round(...)
                tax_details.insert(format!("gross_total_excluded{suffix}"), Value::from(gross_total_excluded));
                // tax_details[f'discount_amount{suffix}'] = float_round(...)
                tax_details.insert(format!("discount_amount{suffix}"), Value::from(discount_amount));
                current_gross_total_excluded += gross_total_excluded;
                current_discount_amount += discount_amount;
                current_raw_discount_amount += raw_discount_amount;
            }
        }

        // Collect the 'total_excluded' (account_tax.py:4768-4776).
        let base_lines_aggregated_values = aggregate_base_lines_tax_details(recs, &base_lines).await?;
        let values_per_grouping_key = aggregate_base_lines_aggregated_values(recs, &base_lines_aggregated_values).await?;
        let values_per_grouping_key =
            req_object(&values_per_grouping_key, "values_per_grouping_key")?.clone();
        let mut expected_total_excluded = 0.0;
        for values in values_per_grouping_key.values() {
            expected_total_excluded += f64_of(values, &format!("total_excluded{suffix}"))?;
        }

        // Fix rounding issues for 'gross_total_excluded' (account_tax.py:4779-4785).
        // Note: 'expected_gross_total_excluded' contains also the
        // 'delta_total_excluded' to put all the difference due to the global
        // taxes rounding on it instead of putting it on 'discount_amount'
        // since the discount won't always be there.
        let expected_gross_total_excluded =
            expected_total_excluded + round_precision(current_raw_discount_amount, rounding)?;
        distribute_delta_on_rounding_residuals(
            &mut base_lines,
            "gross_total_excluded",
            suffix,
            expected_gross_total_excluded - current_gross_total_excluded,
            rounding,
        )?;

        // Fix rounding issues for 'discount_amount' (account_tax.py:4788-4789).
        let expected_discount_amount = expected_gross_total_excluded - expected_total_excluded;
        distribute_delta_on_rounding_residuals(
            &mut base_lines,
            "discount_amount",
            suffix,
            expected_discount_amount - current_discount_amount,
            rounding,
        )?;
        Ok(Ret::Value(base_lines))
    }
}

/// The nested `distribute_delta_on_rounding_residuals(field, delta_amount)`
/// of `_round_raw_gross_total_excluded_and_discount` (account_tax.py:4728):
/// give each cent to the line whose rounding moved it the farthest from its
/// raw amount in the opposite direction. That way, each rounded amount stays
/// within one cent of its raw amount and the rounding of
/// 'gross_total_excluded' and 'discount_amount' can't accumulate in opposite
/// directions on the same line (PEPPOL-EN16931-R040).
fn distribute_delta_on_rounding_residuals(
    base_lines: &mut Value,
    field: &str,
    suffix: &str,
    delta_amount: f64,
    rounding: f64,
) -> OdooResult<()> {
    // nb_of_errors = round(abs(delta_amount) / suffix_currency.rounding)
    let nb_of_errors = py_round3(delta_amount.abs() / rounding);
    if nb_of_errors == 0.0 {
        return Ok(());
    }
    let sign = if delta_amount < 0.0 { -1.0 } else { 1.0 };
    // sorted_base_lines = sorted(base_lines, key=lambda base_line:
    //     float_round(sign * (tax_details[raw_{field}] - tax_details[{field}]),
    //                 precision_digits=6), reverse=True)
    let lines = base_lines
        .as_slice()
        .ok_or_else(|| OdooError::internal("base_lines must be a list"))?;
    let mut order: Vec<(f64, usize)> = Vec::with_capacity(lines.len());
    for (index, base_line) in lines.iter().enumerate() {
        let tax_details = tax_details_of(req_object(base_line, "base_line")?)?;
        let raw = req_f64(tax_details, &format!("raw_{field}{suffix}"))?;
        let rounded = req_f64(tax_details, &format!("{field}{suffix}"))?;
        order.push((round_digits(sign * (raw - rounded), 6)?, index));
    }
    // a stable descending sort, like Python's `sorted(..., reverse=True)`
    order.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let lines = base_lines
        .as_array_mut()
        .ok_or_else(|| OdooError::internal("base_lines must be a list"))?;
    for i in 0..nb_of_errors as usize {
        let index = order[i % order.len()].1;
        add_to_base_line_tax_field(lines, index, &format!("{field}{suffix}"), sign * rounding)?;
    }
    Ok(())
}

method! {
    /// `_round_raw_tax_amounts(self, base_lines_aggregated_values, company,
    /// precision_digits=6, apply_strict_tolerance=False,
    /// in_foreign_currency=True)` (account_tax.py:4792), `@api.model`: round
    /// 'raw_tax_amount[_currency]'/'raw_base_amount[_currency]' according
    /// 'precision_digits' / 'in_foreign_currency'.
    ///
    /// Python mutates the aggregated values in place and returns `None`; the
    /// port returns the updated `base_lines_aggregated_values` instead.
    pub async fn _round_raw_tax_amounts(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let base_lines_aggregated_values: Value = p.get("base_lines_aggregated_values", Value::Bool(false))?;
        let company: Value = p.get("company", Value::Bool(false))?;
        let precision_digits: i64 = p.get("precision_digits", 6)?;
        let apply_strict_tolerance: bool = p.get("apply_strict_tolerance", false)?;
        let in_foreign_currency: bool = p.get("in_foreign_currency", true)?;
        p.done()?;

        let mut base_lines_aggregated_values = base_lines_aggregated_values;
        let mut pairs = pair_items(&base_lines_aggregated_values, "base_lines_aggregated_values")?;
        if pairs.is_empty() {
            // `if not base_lines_aggregated_values: return`
            return Ok(Ret::Value(base_lines_aggregated_values));
        }
        let suffix = if in_foreign_currency { "_currency" } else { "" };

        // suffix_currency = base_lines_aggregated_values[0][0]['currency_id']
        //     if in_foreign_currency else company.currency_id
        let suffix_currency_value = if in_foreign_currency {
            let first_base_line = req_object(&pairs[0].0, "base_lines_aggregated_values[0][0]")?;
            first_base_line
                .get("currency_id")
                .cloned()
                .ok_or_else(|| OdooError::internal("KeyError: base_lines_aggregated_values[0][0]['currency_id']"))?
        } else {
            recs
                .model("res.company")
                .browse(super::ids_of_value(&company))
                .get("currency_id")
                .await?
        };
        let suffix_currency = currency_of(recs, &suffix_currency_value);
        let _ = &suffix_currency; // used through the dynamic helpers below

        // Raw rounding (account_tax.py:4820-4823).
        for (_base_line, aggregated_values) in pairs.iter_mut() {
            let aggregated = req_object_mut(aggregated_values, "aggregated_values")?;
            for values in aggregated.values_mut() {
                let values = req_object_mut(values, "aggregated values")?;
                for field in [format!("raw_tax_amount{suffix}"), format!("raw_base_amount{suffix}")] {
                    let current = req_f64(values, &field)?;
                    values.insert(field, Value::from(round_digits(current, precision_digits)?));
                }
            }
        }

        // Tolerance (account_tax.py:4826-4887).
        if !apply_strict_tolerance {
            base_lines_aggregated_values = encode_pairs(&pairs)?;
            return Ok(Ret::Value(base_lines_aggregated_values));
        }

        let tax_field = format!("tax_amount{suffix}");
        let raw_tax_field = format!("raw_{tax_field}");
        let base_field = format!("base_amount{suffix}");
        let raw_base_field = format!("raw_{base_field}");

        let values_per_grouping_key = aggregate_base_lines_aggregated_values(recs, &encode_pairs(&pairs)?).await?;
        let mut values_per_grouping_key =
            req_object(&values_per_grouping_key, "values_per_grouping_key")?.clone();
        let grouping_keys: Vec<String> = values_per_grouping_key.keys().cloned().collect();
        for grouping_key in grouping_keys {
            let values = values_per_grouping_key
                .get_mut(&grouping_key)
                .and_then(Value::as_object_mut)
                .ok_or_else(|| OdooError::internal("values_per_grouping_key entries must be dicts"))?;
            let raw_base = req_f64(values, &raw_base_field)?;
            let tax_rate = if raw_base != 0.0 { req_f64(values, &raw_tax_field)? / raw_base } else { 0.0 };

            // target_factors = [{'factor': aggregated_values[grouping_key][raw_tax_field],
            //                    'aggregated_values': aggregated_values[grouping_key]}
            //                   for base_line, aggregated_values in base_lines_aggregated_values
            //                   if grouping_key in aggregated_values]
            let mut target_factors: Vec<Value> = Vec::new();
            let mut factor_positions: Vec<usize> = Vec::new();
            for (pair_index, (_base_line, aggregated_values)) in pairs.iter().enumerate() {
                let aggregated = req_object(aggregated_values, "aggregated_values")?;
                if let Some(values_dict) = aggregated.get(&grouping_key) {
                    let values_dict = req_object(values_dict, "aggregated values")?;
                    let factor = req_f64(values_dict, &raw_tax_field)?;
                    target_factors.push(vals! {"factor": factor, "aggregated_values": values_dict.clone()}.into());
                    factor_positions.push(pair_index);
                }
            }

            // Tax amount (account_tax.py:4846-4868).
            let expected_tax_amount = req_f64(values, &tax_field)?;
            let current_raw_tax_amount = req_f64(values, &raw_tax_field)?;
            let delta_raw_amount = get_delta_amount_to_reach_target(
                recs,
                expected_tax_amount,
                &suffix_currency_value,
                current_raw_tax_amount,
                precision_digits,
            )
            .await?;
            let amounts_to_distribute =
                distribute_delta_amount_smoothly(recs, precision_digits, delta_raw_amount, Value::from_vec(target_factors.clone()))
                    .await?;
            for (offset, amount_to_distribute) in amounts_to_distribute.iter().enumerate() {
                // aggregated_values = target_factor['aggregated_values']
                let aggregated_values = aggregated_values_mut(&mut pairs, factor_positions[offset], &grouping_key)?;
                let current = req_f64(aggregated_values, &raw_tax_field)?;
                aggregated_values.insert(raw_tax_field.clone(), Value::from(current + amount_to_distribute));
                let values_current = req_f64(values, &raw_tax_field)?;
                values.insert(raw_tax_field.clone(), Value::from(values_current + amount_to_distribute));
                // if amount_to_distribute and tax_rate:
                if *amount_to_distribute != 0.0 && tax_rate != 0.0 {
                    let aggregated_current = req_f64(aggregated_values, &raw_tax_field)?;
                    let new_raw_base_amount = aggregated_current / tax_rate;
                    let rounded_new_raw_base_amount = round_digits(new_raw_base_amount, precision_digits)?;
                    let values_base = req_f64(values, &raw_base_field)?;
                    let aggregated_base = req_f64(aggregated_values, &raw_base_field)?;
                    values.insert(raw_base_field.clone(), Value::from(values_base + rounded_new_raw_base_amount - aggregated_base));
                    aggregated_values.insert(raw_base_field.clone(), Value::from(rounded_new_raw_base_amount));
                }
            }

            // Base amount (account_tax.py:4870-4887).
            if tax_rate != 0.0 {
                let current_tax_raw_base_amount = (current_raw_tax_amount + delta_raw_amount) / tax_rate;
                let values_base = req_f64(values, &raw_base_field)?;
                let delta_raw_amount = get_delta_amount_to_reach_target(
                    recs,
                    current_tax_raw_base_amount,
                    &suffix_currency_value,
                    values_base,
                    precision_digits,
                )
                .await?;
                let amounts_to_distribute = distribute_delta_amount_smoothly(
                    recs,
                    precision_digits,
                    delta_raw_amount,
                    Value::from_vec(target_factors),
                )
                .await?;
                for (offset, amount_to_distribute) in amounts_to_distribute.iter().enumerate() {
                    let aggregated_values = aggregated_values_mut(&mut pairs, factor_positions[offset], &grouping_key)?;
                    let current = req_f64(aggregated_values, &raw_base_field)?;
                    aggregated_values.insert(raw_base_field.clone(), Value::from(current + amount_to_distribute));
                    let values_current = req_f64(values, &raw_base_field)?;
                    values.insert(raw_base_field.clone(), Value::from(values_current + amount_to_distribute));
                }
            }
        }

        Ok(Ret::Value(encode_pairs(&pairs)?))
    }
}

/// The mutable `aggregated_values[grouping_key]` dict of the pair at
/// ``position`` of an owned `base_lines_aggregated_values`.
fn aggregated_values_mut<'a>(
    pairs: &'a mut [(Value, Value)],
    position: usize,
    grouping_key: &str,
) -> OdooResult<&'a mut Object> {
    let pair = pairs
        .get_mut(position)
        .ok_or_else(|| OdooError::internal("aggregated pair is out of range"))?;
    let aggregated = req_object_mut(&mut pair.1, "aggregated_values")?;
    req_object_mut(
        aggregated
            .get_mut(grouping_key)
            .ok_or_else(|| OdooError::internal(format!("KeyError: aggregated_values[{grouping_key:?}]")))?,
        "aggregated values",
    )
}

/// The `Value::Array` (of pair arrays) encoding of the owned
/// `(base_line, aggregated_values)` pairs. The input pairs may have been
/// Python tuples; the decoded-then-re-encoded form is the list shape the
/// dynamic calls carry.
fn encode_pairs(pairs: &[(Value, Value)]) -> OdooResult<Value> {
    let items = pairs
        .iter()
        .map(|(base_line, aggregated)| {
            Value::from_vec(vec![base_line.clone(), aggregated.clone()])
        })
        .collect::<Vec<_>>();
    Ok(Value::from_vec(items))
}
