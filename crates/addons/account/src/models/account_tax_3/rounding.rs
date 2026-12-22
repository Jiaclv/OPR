//! The target-factor distribution and the tax-details rounding of
//! `account.tax` (`odoo/addons/account/models/account_tax.py`
//! lines 1835-2332): `_normalize_target_factors`,
//! `_distribute_delta_amount_smoothly`, `_round_tax_details_tax_amounts`,
//! `_round_tax_details_base_lines`,
//! `_round_tax_details_tax_amounts_from_tax_lines` and
//! `_round_base_lines_tax_details`.
//!
//! Python mutates the base line dicts in place; the port returns the updated
//! base lines (the dynamic-call contract of the account.tax units — the
//! Python methods here return `None`). The distributed amounts are written
//! back through index paths into `base_line['tax_details']['taxes_data']`
//! (see the aggregator module), the port's stand-in for Python's dict
//! aliasing.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::aggregate::{
    aggregate_base_lines_aggregated_values, aggregate_base_lines_tax_details, Grouping,
};
use super::{
    currency_decimal_places, currency_is_zero, currency_recs, currency_round, f64_of, ids_of_value, m2o_id_of,
    precision_rounding_of, py_round3, req_f64, req_object, req_object_mut, req_value, tax_details_mut, tax_details_of,
    taxes_data_mut, taxes_data_of,
};
use odoo_tools::float_utils::float_is_zero;

// ---------------------------------------------------------------------------
// `_normalize_target_factors` (account_tax.py:1836)
// ---------------------------------------------------------------------------

/// The result of `_normalize_target_factors` (the Python dict, native form).
#[derive(Clone, Debug)]
pub(super) struct NormalizedFactors {
    pub plus_factors: Vec<(usize, f64)>,
    pub neg_factors: Vec<(usize, f64)>,
    pub sum_of_factors: f64,
    pub plus_sum_of_factors: f64,
    pub neg_sum_of_factors: f64,
}

/// The body of `_normalize_target_factors`: normalize the factors passed as
/// parameter to have a distribution having a sum of 1.
pub(super) fn normalize_target_factors(factors: &[f64], allow_negative_factors: bool) -> NormalizedFactors {
    let indexed: Vec<(usize, f64)> = factors
        .iter()
        .enumerate()
        .map(|(i, factor)| (i, if allow_negative_factors { *factor } else { factor.abs() }))
        .collect();
    let mut plus_factors: Vec<(usize, f64)> = indexed.iter().copied().filter(|(_, factor)| *factor >= 0.0).collect();
    let mut neg_factors: Vec<(usize, f64)> = indexed.iter().copied().filter(|(_, factor)| *factor < 0.0).collect();
    // Python sorts in place, `reverse=True` for the plus factors; both sorts
    // are stable, like Rust's `sort_by`
    plus_factors.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    neg_factors.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
    let sum_of_factors: f64 = indexed.iter().map(|(_, factor)| factor).sum();
    let plus_sum_of_factors: f64 = plus_factors.iter().map(|(_, factor)| factor).sum();
    let neg_sum_of_factors: f64 = neg_factors.iter().map(|(_, factor)| -factor).sum();
    let plus_factors = plus_factors
        .iter()
        .map(|(i, factor)| {
            (
                *i,
                if plus_sum_of_factors != 0.0 {
                    factor / plus_sum_of_factors
                } else {
                    1.0 / plus_factors.len() as f64
                },
            )
        })
        .collect();
    let neg_factors = neg_factors
        .iter()
        .map(|(i, factor)| {
            (
                *i,
                if neg_sum_of_factors != 0.0 {
                    factor / neg_sum_of_factors
                } else {
                    1.0 / neg_factors.len() as f64
                },
            )
        })
        .collect();
    NormalizedFactors {
        plus_factors,
        neg_factors,
        sum_of_factors,
        plus_sum_of_factors,
        neg_sum_of_factors,
    }
}

method! {
    /// `_normalize_target_factors(self, target_factors,
    /// allow_negative_factors=False)` — `@api.model` (account_tax.py:1836).
    /// Mirror of the same method in account_tax.js. PLZ KEEP BOTH METHODS
    /// CONSISTENT WITH EACH OTHERS.
    ///
    /// :param target_factors:          A list of dictionary containing at
    ///                                 least 'factor' being the weight
    ///                                 defining how much delta will be
    ///                                 allocated to this factor.
    /// :param allow_negative_factors:  Allow negative factors.
    /// :return:                        A dict of tuple lists
    ///                                 <index, normalized_factor>
    ///                                 ('plus_factors' / 'neg_factors')
    ///                                 with the three sums.
    pub async fn _normalize_target_factors(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let target_factors: Value = p.get("target_factors", Value::Bool(false))?;
        let allow_negative_factors: bool = p.get("allow_negative_factors", false)?;
        p.done()?;
        let _ = recs;
        let factors = factors_of(&target_factors)?;
        let normalized = normalize_target_factors(&factors, allow_negative_factors);
        let pairs = |factors: &[(usize, f64)]| {
            Value::from_vec(
                factors
                    .iter()
                    .map(|(i, factor)| Value::Array(vec![Value::Int(*i as i64), Value::from(*factor)]))
                    .collect::<Vec<_>>(),
            )
        };
        Ok(Ret::Value(v!({
            "plus_factors": pairs(&normalized.plus_factors),
            "neg_factors": pairs(&normalized.neg_factors),
            "sum_of_factors": Value::from(normalized.sum_of_factors),
            "plus_sum_of_factors": Value::from(normalized.plus_sum_of_factors),
            "neg_sum_of_factors": Value::from(normalized.neg_sum_of_factors),
        })))
    }
}

/// The weights of a `target_factors` list (Python `target_factor['factor']`).
pub(super) fn factors_of(target_factors: &Value) -> OdooResult<Vec<f64>> {
    let items = target_factors
        .as_slice()
        .map(|items| items.to_vec())
        .unwrap_or_default();
    let mut factors = Vec::with_capacity(items.len());
    for target_factor in items {
        let target_factor = req_object(&target_factor, "target_factors entry")?;
        factors.push(req_f64(target_factor, "factor")?);
    }
    Ok(factors)
}

// ---------------------------------------------------------------------------
// `_distribute_delta_amount_smoothly` (account_tax.py:1873)
// ---------------------------------------------------------------------------

/// The body of `_distribute_delta_amount_smoothly`: distribute
/// 'delta_amount' across the factors passed as parameter.
///
/// For example, if 'delta_amount' = 0.03 and precision_digits is 3 and target
/// factors is a list of 3 factors: a) 0.4, b) 0.3, c) 0.3 — the delta is
/// distributed first on a) then b) then c): a) takes 30 * 0.4 = 12 units, b &
/// c) 30 * 0.3 = 9 units each; the result is [0.012, 0.009, 0.009].
pub(super) fn distribute_delta_amount_smoothly(
    precision_digits: i64,
    delta_amount: f64,
    factors: &[f64],
    allow_negative_factors: bool,
) -> OdooResult<Vec<f64>> {
    if factors.is_empty() {
        return Ok(Vec::new());
    }

    let precision_rounding = precision_rounding_of(precision_digits)?;
    let mut amounts_to_distribute = vec![0.0; factors.len()];
    if float_is_zero(delta_amount, Some(precision_digits), None)? {
        return Ok(amounts_to_distribute);
    }

    let sign: f64 = if delta_amount < 0.0 { -1.0 } else { 1.0 };

    // Distribute using the factor first.
    let normalize_results = normalize_target_factors(factors, allow_negative_factors);
    let sum_of_factors = normalize_results.sum_of_factors;
    let plus_delta_factor = if sum_of_factors != 0.0 {
        normalize_results.plus_sum_of_factors / sum_of_factors
    } else {
        0.0
    };
    let neg_delta_factor = if sum_of_factors != 0.0 {
        normalize_results.neg_sum_of_factors / sum_of_factors
    } else {
        0.0
    };

    for (sign_factor, signed_factors, delta_factor) in [
        (1.0, &normalize_results.plus_factors, plus_delta_factor),
        (-1.0, &normalize_results.neg_factors, neg_delta_factor),
    ] {
        // Python: `round(abs(delta_amount * delta_factor / precision_rounding))`
        let nb_of_errors = py_round3((delta_amount * delta_factor / precision_rounding).abs()) as i64;
        let mut remaining_errors = nb_of_errors;

        for (index, factor) in signed_factors.iter() {
            if remaining_errors == 0 {
                break;
            }

            let nb_of_amount_to_distribute =
                (py_round3(sign_factor * factor * nb_of_errors as f64) as i64).min(remaining_errors);

            remaining_errors -= nb_of_amount_to_distribute;
            let amount_to_distribute = sign_factor * sign * nb_of_amount_to_distribute as f64 * precision_rounding;
            amounts_to_distribute[*index] += amount_to_distribute;
        }

        // Distribute the remaining cents across the factors.
        // There are sorted by the biggest first.
        // Since the factors are normalized, the residual number of cents can't be higher than the number of factors.
        for index in 0..remaining_errors {
            let (target_index, _) = signed_factors[index as usize];
            amounts_to_distribute[target_index] += sign_factor * sign * precision_rounding;
        }
    }

    Ok(amounts_to_distribute)
}

method! {
    /// `_distribute_delta_amount_smoothly(self, precision_digits,
    /// delta_amount, target_factors, allow_negative_factors=False)` —
    /// `@api.model` (account_tax.py:1873). Mirror of the same method in
    /// account_tax.js. PLZ KEEP BOTH METHODS CONSISTENT WITH EACH OTHERS.
    ///
    /// :param precision_digits:        The decimal places of the delta.
    /// :param delta_amount:            The delta amount to be distributed.
    /// :param target_factors:          A list of dictionary containing at
    ///                                 least 'factor' being the weight
    ///                                 defining how much delta will be
    ///                                 allocated to this factor.
    /// :param allow_negative_factors:  Allow negative factors.
    /// :return:                        A list of floats, one per element in
    ///                                 'target_factors'.
    pub async fn _distribute_delta_amount_smoothly(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let precision_digits: i64 = p.get("precision_digits", 0)?;
        let delta_amount: f64 = p.get("delta_amount", 0.0)?;
        let target_factors: Value = p.get("target_factors", Value::Bool(false))?;
        let allow_negative_factors: bool = p.get("allow_negative_factors", false)?;
        p.done()?;
        let _ = recs;
        let factors = factors_of(&target_factors)?;
        let amounts = distribute_delta_amount_smoothly(precision_digits, delta_amount, &factors, allow_negative_factors)?;
        Ok(Ret::Value(Value::from_vec(
            amounts.into_iter().map(Value::from).collect::<Vec<_>>(),
        )))
    }
}

// ---------------------------------------------------------------------------
// Shared plumbing of the rounders
// ---------------------------------------------------------------------------

/// The base line dicts of a `base_lines` argument (`Value::Array` of dicts).
pub(super) fn base_line_objects(base_lines: &[Value]) -> OdooResult<Vec<Object>> {
    let mut objects = Vec::with_capacity(base_lines.len());
    for base_line in base_lines {
        objects.push(req_object(base_line, "base_lines entry")?.clone());
    }
    Ok(objects)
}

/// The tax_data dict at `taxes_data[tax_index]` of a base line.
fn tax_data_of<'a>(base_line: &'a Object, tax_index: usize) -> OdooResult<&'a Object> {
    let taxes_data = taxes_data_of(base_line)?;
    let tax_data = taxes_data
        .get(tax_index)
        .ok_or_else(|| OdooError::internal(format!("IndexError: taxes_data[{tax_index}]")))?;
    req_object(tax_data, "taxes_data entry")
}

/// `tax_data[field] += amount` on the tax data at `taxes_data[tax_index]` of
/// `base_lines[base_line_index]` (the write-back of a distributed amount).
fn add_amount_to_tax_data(
    base_lines: &mut [Value],
    base_line_index: usize,
    tax_index: usize,
    field: &str,
    amount: f64,
) -> OdooResult<()> {
    let taxes_data = taxes_data_mut(req_object_mut(
        base_lines
            .get_mut(base_line_index)
            .ok_or_else(|| OdooError::internal(format!("IndexError: base_lines[{base_line_index}]")))?,
        "base_lines entry",
    )?)?;
    let tax_data = taxes_data
        .get_mut(tax_index)
        .ok_or_else(|| OdooError::internal(format!("IndexError: taxes_data[{tax_index}]")))?;
    let tax_data = req_object_mut(tax_data, "taxes_data entry")?;
    let current = req_f64(tax_data, field)?;
    tax_data.insert(field.to_string(), Value::from(current + amount));
    Ok(())
}

/// `base_line['tax_details'][field] += amount`.
fn add_amount_to_tax_details(base_lines: &mut [Value], base_line_index: usize, field: &str, amount: f64) -> OdooResult<()> {
    let tax_details = tax_details_mut(req_object_mut(
        base_lines
            .get_mut(base_line_index)
            .ok_or_else(|| OdooError::internal(format!("IndexError: base_lines[{base_line_index}]")))?,
        "base_lines entry",
    )?)?;
    let current = req_f64(tax_details, field)?;
    tax_details.insert(field.to_string(), Value::from(current + amount));
    Ok(())
}

/// The tax `(path, factor)` pairs Python builds as
/// `{'factor': tax_data[f'{field}'], 'tax_data': tax_data}` for every
/// aggregated tax_data entry of a grouping.
fn tax_amount_factor_paths(
    objects: &[Object],
    tax_paths: &[(usize, Vec<usize>)],
    field: &str,
) -> OdooResult<Vec<((usize, usize), f64)>> {
    let mut paths = Vec::new();
    for (base_line_index, tax_indexes) in tax_paths {
        for tax_index in tax_indexes {
            let factor = req_f64(tax_data_of(&objects[*base_line_index], *tax_index)?, field)?;
            paths.push(((*base_line_index, *tax_index), factor));
        }
    }
    Ok(paths)
}

/// The `(base line index, factor)` pairs Python builds as
/// `{'factor': <value read from the base line>, 'base_line': base_line}`.
fn base_line_factor_paths(
    objects: &[Object],
    tax_paths: &[(usize, Vec<usize>)],
    field: &str,
) -> OdooResult<Vec<(usize, f64)>> {
    let mut paths = Vec::new();
    for (base_line_index, _tax_indexes) in tax_paths {
        let factor = req_f64(tax_details_of(&objects[*base_line_index])?, field)?;
        paths.push((*base_line_index, factor));
    }
    Ok(paths)
}

/// Distribute `delta_amount` over the factors of `paths` and run `apply` per
/// distributed amount (Python's `zip(target_factors, amounts_to_distribute)`
/// loop).
async fn distribute_and_apply<T: Copy>(
    _recs: &Records,
    delta_currency: &Records,
    delta_amount: f64,
    paths: &[(T, f64)],
    mut apply: impl FnMut(T, f64) -> OdooResult<()>,
) -> OdooResult<()> {
    let factors: Vec<f64> = paths.iter().map(|(_, factor)| *factor).collect();
    let amounts_to_distribute = distribute_delta_amount_smoothly(
        currency_decimal_places(delta_currency).await?,
        delta_amount,
        &factors,
        false,
    )?;
    for ((path, _), amount_to_distribute) in paths.iter().zip(amounts_to_distribute) {
        apply(*path, amount_to_distribute)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// `_round_tax_details_tax_amounts` (account_tax.py:1941)
// ---------------------------------------------------------------------------

/// The body of `_round_tax_details_tax_amounts`: dispatch the delta in term
/// of tax amounts across the tax details when dealing with the
/// 'round_globally' method.
///
/// Suppose 2 lines with quantity=12.12, price_unit=12.12 and a tax of 23%:
/// the tax of each line is computed as round(12.12 * 12.12 * 0.23) = 33.79;
/// the expected tax amount of the whole document is
/// round(12.12 * 12.12 * 0.23 * 2) = 67.57; the delta in term of tax amount
/// is 67.57 - 33.79 - 33.79 = -0.01.
pub(super) async fn round_tax_details_tax_amounts(
    recs: &Records,
    base_lines: &mut [Value],
    company: &Records,
    mode: &str,
) -> OdooResult<()> {
    let objects = base_line_objects(base_lines)?;
    let pairs = aggregate_base_lines_tax_details(recs, &objects, Grouping::TaxAmounts).await?;
    let values_per_grouping_key = aggregate_base_lines_aggregated_values(&pairs)?;
    let company_currency = company.recs("currency_id").await?;
    for entry in values_per_grouping_key.values() {
        let grouping_key = match &entry.key {
            Some(key) if key.is_truthy() => key,
            _ => continue,
        };
        let grouping_key = req_object(grouping_key, "grouping_key")?;
        let price_include = grouping_key.get("price_include").map(Value::is_truthy).unwrap_or(false);
        let currency = currency_recs(recs, req_value(grouping_key, "currency")?);
        for (delta_currency_indicator, delta_currency) in
            [("_currency", currency.clone()), ("", company_currency.clone())]
        {
            // Tax amount.
            let raw_total_tax_amount = req_f64(&entry.values, &format!("target_tax_amount{delta_currency_indicator}"))?;
            let rounded_raw_total_tax_amount = currency_round(&delta_currency, raw_total_tax_amount).await?;
            let total_tax_amount = req_f64(&entry.values, &format!("tax_amount{delta_currency_indicator}"))?;
            let delta_total_tax_amount = rounded_raw_total_tax_amount - total_tax_amount;

            if !currency_is_zero(&delta_currency, delta_total_tax_amount).await? {
                let paths =
                    tax_amount_factor_paths(&objects, &entry.tax_paths, &format!("raw_tax_amount{delta_currency_indicator}"))?;
                let field = format!("tax_amount{delta_currency_indicator}");
                distribute_and_apply(recs, &delta_currency, delta_total_tax_amount, &paths, |(bl, ti), amount| {
                    add_amount_to_tax_data(base_lines, bl, ti, &field, amount)
                })
                .await?;
            }

            // Base amount.
            let raw_total_base_amount = req_f64(&entry.values, &format!("target_base_amount{delta_currency_indicator}"))?;
            let delta_total_base_amount;
            if (mode == "mixed" && price_include) || mode == "included" {
                let raw_total_amount = raw_total_base_amount + raw_total_tax_amount;
                let rounded_raw_total_amount = currency_round(&delta_currency, raw_total_amount).await?;
                let total_amount = req_f64(&entry.values, &format!("base_amount{delta_currency_indicator}"))?
                    + total_tax_amount
                    + delta_total_tax_amount;
                delta_total_base_amount = rounded_raw_total_amount - total_amount;
            } else if (mode == "mixed" && !price_include) || mode == "excluded" {
                let rounded_raw_total_base_amount = currency_round(&delta_currency, raw_total_base_amount).await?;
                let total_base_amount = req_f64(&entry.values, &format!("base_amount{delta_currency_indicator}"))?;
                delta_total_base_amount = rounded_raw_total_base_amount - total_base_amount;
            } else {
                // Python: `delta_total_base_amount` unbound on an unknown
                // mode, the `NameError` of the next statement
                return Err(OdooError::internal(format!("unknown mode {mode:?}")));
            }

            if !currency_is_zero(&delta_currency, delta_total_base_amount).await? {
                let paths =
                    tax_amount_factor_paths(&objects, &entry.tax_paths, &format!("raw_base_amount{delta_currency_indicator}"))?;
                let field = format!("base_amount{delta_currency_indicator}");
                distribute_and_apply(recs, &delta_currency, delta_total_base_amount, &paths, |(bl, ti), amount| {
                    add_amount_to_tax_data(base_lines, bl, ti, &field, amount)
                })
                .await?;
            }
        }
    }
    Ok(())
}

method! {
    /// `_round_tax_details_tax_amounts(self, base_lines, company,
    /// mode='mixed')` — `@api.model` (account_tax.py:1941). Mirror of the
    /// same method in account_tax.js. PLZ KEEP BOTH METHODS CONSISTENT WITH
    /// EACH OTHERS.
    ///
    /// :param mode: The mode to round taxes:
    ///     * excluded: Round base and tax independently.
    ///     * included: Round base + tax, then subtract the tax and round the
    ///       base according the remaining amount.
    ///     * mixed: Round 'excluded' or 'included' depending if the tax is
    ///       price-included or not.
    /// :return: The updated base lines (Python mutates them in place).
    pub async fn _round_tax_details_tax_amounts(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let base_lines: Value = p.get("base_lines", Value::Bool(false))?;
        let company_value: Value = p.get("company", Value::Bool(false))?;
        let mode: String = p.get("mode", "mixed".to_string())?;
        p.done()?;
        let company = recs.model("res.company").browse(ids_of_value(&company_value));
        let mut lines = base_lines.as_slice().map(|items| items.to_vec()).unwrap_or_default();
        round_tax_details_tax_amounts(recs, &mut lines, &company, &mode).await?;
        Ok(Ret::Value(Value::from_vec(lines)))
    }
}

// ---------------------------------------------------------------------------
// `_round_tax_details_base_lines` (account_tax.py:2039)
// ---------------------------------------------------------------------------

/// The body of `_round_tax_details_base_lines`: additional global rounding
/// depending on if the taxes are included or excluded in price.
///
/// This method does not modify the rounding in `taxes_data`, rather it
/// computes an adjustment for `tax_details['total_excluded{_currency}']` and
/// stores it as `tax_details['delta_total_excluded{_currency}']`.
///
/// Suppose 2 lines, both having quantity=12.12, price_unit=12.12, tax=23%:
/// the base amount of each line is computed as round(12.12 * 12.12) = 146.89;
/// the expected base amount of the whole document is
/// round(12.12 * 12.12 * 2) = 293.79; the delta in term of base amount is
/// 293.79 - 146.89 - 146.89 = 0.01.
pub(super) async fn round_tax_details_base_lines(
    recs: &Records,
    base_lines: &mut [Value],
    company: &Records,
    mode: &str,
) -> OdooResult<()> {
    let objects = base_line_objects(base_lines)?;
    let pairs = aggregate_base_lines_tax_details(recs, &objects, Grouping::TaxBaseLines).await?;
    let values_per_grouping_key = aggregate_base_lines_aggregated_values(&pairs)?;
    let company_currency = company.recs("currency_id").await?;
    for entry in values_per_grouping_key.values() {
        // the grouping function of this method always returns a dict
        let grouping_key = entry
            .key
            .as_ref()
            .ok_or_else(|| OdooError::internal("the tax-details grouping key must be a dict"))?;
        let grouping_key = req_object(grouping_key, "grouping_key")?;

        let mut current_mode = mode.to_string();
        if mode == "mixed" {
            current_mode = "included".to_string();
            'pairs: for (base_line_index, tax_indexes) in &entry.tax_paths {
                let base_line = &objects[*base_line_index];
                let line_currency = currency_recs(recs, req_value(base_line, "currency_id")?);
                for tax_index in tax_indexes {
                    let tax_data = tax_data_of(base_line, *tax_index)?;
                    // `any(not tax_data['price_include'] for tax_data in taxes_data
                    //      if not line_currency.is_zero(tax_data['tax_amount_currency'])
                    //      or not company.currency_id.is_zero(tax_data['tax_amount']))`
                    if !currency_is_zero(&line_currency, req_f64(tax_data, "tax_amount_currency")?).await?
                        || !currency_is_zero(&company_currency, req_f64(tax_data, "tax_amount")?).await?
                    {
                        if !req_value(tax_data, "price_include")?.is_truthy() {
                            current_mode = "excluded".to_string();
                            break 'pairs;
                        }
                    }
                }
            }
        }

        let currency = currency_recs(recs, req_value(grouping_key, "currency")?);
        for (delta_currency_indicator, delta_currency) in
            [("_currency", currency.clone()), ("", company_currency.clone())]
        {
            let delta_total_excluded;
            let factor_field;
            if current_mode == "excluded" {
                // Price-excluded rounding.
                let raw_total_excluded = req_f64(&entry.values, &format!("target_total_excluded{delta_currency_indicator}"))?;
                let rounded_raw_total_excluded = currency_round(&delta_currency, raw_total_excluded).await?;
                let total_excluded = req_f64(&entry.values, &format!("total_excluded{delta_currency_indicator}"))?;
                delta_total_excluded = rounded_raw_total_excluded - total_excluded;
                factor_field = format!("raw_total_excluded{delta_currency_indicator}");
            } else {
                // Price-included rounding.
                let raw_total_included = req_f64(&entry.values, &format!("target_total_excluded{delta_currency_indicator}"))?
                    + req_f64(&entry.values, &format!("target_tax_amount{delta_currency_indicator}"))?;
                let rounded_raw_total_included = currency_round(&delta_currency, raw_total_included).await?;
                let total_included = req_f64(&entry.values, &format!("total_excluded{delta_currency_indicator}"))?
                    + req_f64(&entry.values, &format!("tax_amount{delta_currency_indicator}"))?;
                delta_total_excluded = rounded_raw_total_included - total_included;
                factor_field = format!("raw_total_included{delta_currency_indicator}");
            }

            let paths = base_line_factor_paths(&objects, &entry.tax_paths, &factor_field)?;
            let field = format!("delta_total_excluded{delta_currency_indicator}");
            distribute_and_apply(recs, &delta_currency, delta_total_excluded, &paths, |bl, amount| {
                add_amount_to_tax_details(base_lines, bl, &field, amount)
            })
            .await?;
        }
    }
    Ok(())
}

method! {
    /// `_round_tax_details_base_lines(self, base_lines, company,
    /// mode='mixed')` — `@api.model` (account_tax.py:2039). Mirror of the
    /// same method in account_tax.js. PLZ KEEP BOTH METHODS CONSISTENT WITH
    /// EACH OTHERS.
    ///
    /// :return: The updated base lines (Python mutates them in place).
    pub async fn _round_tax_details_base_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let base_lines: Value = p.get("base_lines", Value::Bool(false))?;
        let company_value: Value = p.get("company", Value::Bool(false))?;
        let mode: String = p.get("mode", "mixed".to_string())?;
        p.done()?;
        let company = recs.model("res.company").browse(ids_of_value(&company_value));
        let mut lines = base_lines.as_slice().map(|items| items.to_vec()).unwrap_or_default();
        round_tax_details_base_lines(recs, &mut lines, &company, &mode).await?;
        Ok(Ret::Value(Value::from_vec(lines)))
    }
}

// ---------------------------------------------------------------------------
// `_round_tax_details_tax_amounts_from_tax_lines` (account_tax.py:2144)
// ---------------------------------------------------------------------------

/// The body of `_round_tax_details_tax_amounts_from_tax_lines`: if tax lines
/// are provided, the totals will be aggregated according them. At this
/// point, everything is rounded and won't change anymore.
pub(super) async fn round_tax_details_tax_amounts_from_tax_lines(
    recs: &Records,
    base_lines: &mut [Value],
    company: &Records,
    tax_lines: &Value,
) -> OdooResult<()> {
    let tax_line_items = tax_lines.as_slice().map(|items| items.to_vec()).unwrap_or_default();
    if tax_line_items.is_empty() {
        return Ok(());
    }

    let rep_line_model = recs.model("account.tax.repartition.line");
    // `defaultdict(lambda: {'currency': None, 'tax_amount_currency': 0.0, 'tax_amount': 0.0})`
    // (the stored currency is never read back in Python; the port keeps the
    // two amounts only)
    let mut total_per_tax_line_key: super::OrderedMap<(f64, f64)> = super::OrderedMap::new();
    for tax_line in &tax_line_items {
        let tax_line = req_object(tax_line, "tax_lines entry")?;
        let tax_rep = rep_line_model.browse(ids_of_value(req_value(tax_line, "tax_repartition_line_id")?));
        let sign = req_f64(tax_line, "sign")?;
        let tax_value = ids_value_of_rep_tax(&tax_rep).await?;
        let currency_value = req_value(tax_line, "currency_id")?.clone();
        let document_type = tax_rep.get("document_type").await?.to_string();
        // `tax_line_key = (tax.id, currency.id, tax_rep.document_type == 'refund')`
        let tax_line_key = dumps_key(&[
            m2o_id_of(&tax_value)?,
            m2o_id_of(&currency_value)?,
            Value::from(document_type == "refund"),
        ]);
        let amount_currency = req_f64(tax_line, "amount_currency")?;
        let balance = req_f64(tax_line, "balance")?;
        let entry = total_per_tax_line_key.entry_or_insert(tax_line_key, (0.0, 0.0));
        entry.0 += sign * amount_currency;
        entry.1 += sign * balance;
    }

    let objects = base_line_objects(base_lines)?;
    let pairs = aggregate_base_lines_tax_details(recs, &objects, Grouping::TaxAmountsFromTaxLines).await?;
    let values_per_grouping_key = aggregate_base_lines_aggregated_values(&pairs)?;
    let company_currency = company.recs("currency_id").await?;
    for entry in values_per_grouping_key.values() {
        let grouping_key = match &entry.key {
            Some(key) if key.is_truthy() => key,
            _ => continue,
        };
        let grouping_key = req_object(grouping_key, "grouping_key")?;
        let currency = currency_recs(recs, req_value(grouping_key, "currency")?);
        // `tax_line_key = (grouping_key['tax'].id, currency.id, grouping_key['is_refund'])`
        let tax_line_key = dumps_key(&[
            m2o_id_of(req_value(grouping_key, "tax")?)?,
            m2o_id_of(req_value(grouping_key, "currency")?)?,
            req_value(grouping_key, "is_refund")?.clone(),
        ]);
        let (key_tax_amount_currency, key_tax_amount) = match total_per_tax_line_key.get(&tax_line_key) {
            Some(entry) => *entry,
            None => continue,
        };

        for (delta_currency_indicator, delta_currency) in
            [("_currency", currency.clone()), ("", company_currency.clone())]
        {
            let current_total_tax_amount = req_f64(&entry.values, &format!("tax_amount{delta_currency_indicator}"))?;
            // `if not current_total_tax_amount: continue`
            if current_total_tax_amount == 0.0 {
                continue;
            }

            let target_total_tax_amount = if delta_currency_indicator == "_currency" {
                key_tax_amount_currency
            } else {
                key_tax_amount
            };
            let delta_total_tax_amount = target_total_tax_amount - current_total_tax_amount;

            let paths = tax_amount_factor_paths(&objects, &entry.tax_paths, &format!("tax_amount{delta_currency_indicator}"))?;
            let field = format!("tax_amount{delta_currency_indicator}");
            distribute_and_apply(recs, &delta_currency, delta_total_tax_amount, &paths, |(bl, ti), amount| {
                add_amount_to_tax_data(base_lines, bl, ti, &field, amount)
            })
            .await?;
        }
    }
    Ok(())
}

/// `tax_rep.tax_id` as an ids value.
async fn ids_value_of_rep_tax(tax_rep: &Records) -> OdooResult<Value> {
    let tax = tax_rep.recs("tax_id").await?;
    Ok(super::ids_value(&tax))
}

/// The canonical JSON key of a Python tuple (the `tax_line_key` keys).
fn dumps_key(items: &[Value]) -> String {
    super::dumps_sorted_ascii(&Value::Tuple(items.to_vec()))
}

method! {
    /// `_round_tax_details_tax_amounts_from_tax_lines(self, base_lines,
    /// company, tax_lines)` — `@api.model` (account_tax.py:2144). [!] Only
    /// added python-side.
    ///
    /// :param tax_lines: An optional list of tax lines generated using the
    ///                   '_prepare_tax_line_for_taxes_computation' method. If
    ///                   specified, the tax amounts will be computed based on
    ///                   those existing tax lines. It's used to keep the
    ///                   manual tax amounts set by the user.
    /// :return: The updated base lines (Python mutates them in place).
    pub async fn _round_tax_details_tax_amounts_from_tax_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let base_lines: Value = p.get("base_lines", Value::Bool(false))?;
        let company_value: Value = p.get("company", Value::Bool(false))?;
        let tax_lines: Value = p.get("tax_lines", Value::Bool(false))?;
        p.done()?;
        let company = recs.model("res.company").browse(ids_of_value(&company_value));
        let mut lines = base_lines.as_slice().map(|items| items.to_vec()).unwrap_or_default();
        round_tax_details_tax_amounts_from_tax_lines(recs, &mut lines, &company, &tax_lines).await?;
        Ok(Ret::Value(Value::from_vec(lines)))
    }
}

// ---------------------------------------------------------------------------
// `_round_base_lines_tax_details` (account_tax.py:2223)
// ---------------------------------------------------------------------------

/// The body of `_round_base_lines_tax_details`: round the 'tax_details' added
/// to base_lines with the '_add_accounting_data_to_base_line_tax_details'.
/// This method performs all the rounding and take care of rounding issues
/// that could appear when using the 'round_globally' tax computation method,
/// specially if some price included taxes are involved.
pub(super) async fn round_base_lines_tax_details(
    recs: &Records,
    base_lines: &mut [Value],
    company: &Records,
    tax_lines: &Value,
) -> OdooResult<()> {
    let company_currency = company.recs("currency_id").await?;

    // Raw rounding.
    for base_line_index in 0..base_lines.len() {
        let line_currency = currency_recs(
            recs,
            req_value(req_object(&base_lines[base_line_index], "base_line")?, "currency_id")?,
        );
        for (suffix, currency) in [("_currency", line_currency.clone()), ("", company_currency.clone())] {
            let total_excluded_field = format!("total_excluded{suffix}");
            let raw_total_excluded = {
                let tax_details = tax_details_of(req_object(&base_lines[base_line_index], "base_line")?)?;
                req_f64(tax_details, &format!("raw_{total_excluded_field}"))?
            };
            let rounded = currency_round(&currency, raw_total_excluded).await?;
            {
                let tax_details = tax_details_mut(req_object_mut(&mut base_lines[base_line_index], "base_line")?)?;
                tax_details.insert(total_excluded_field.clone(), Value::from(rounded));
            }
            let taxes_count = taxes_data_of(req_object(&base_lines[base_line_index], "base_line")?)?.len();
            for tax_data_index in 0..taxes_count {
                for prefix in ["base", "tax"] {
                    let field = format!("{prefix}_amount{suffix}");
                    let raw = {
                        let taxes_data = taxes_data_of(req_object(&base_lines[base_line_index], "base_line")?)?;
                        let tax_data = req_object(
                            taxes_data
                                .get(tax_data_index)
                                .ok_or_else(|| OdooError::internal(format!("IndexError: taxes_data[{tax_data_index}]")))?,
                            "taxes_data entry",
                        )?;
                        req_f64(tax_data, &format!("raw_{field}"))?
                    };
                    let rounded = currency_round(&currency, raw).await?;
                    let taxes_data = taxes_data_mut(req_object_mut(&mut base_lines[base_line_index], "base_line")?)?;
                    let tax_data = req_object_mut(
                        taxes_data
                            .get_mut(tax_data_index)
                            .ok_or_else(|| OdooError::internal(format!("IndexError: taxes_data[{tax_data_index}]")))?,
                        "taxes_data entry",
                    )?;
                    tax_data.insert(field, Value::from(rounded));
                }
            }
        }
    }

    // Apply 'manual_tax_amounts'.
    for base_line_index in 0..base_lines.len() {
        let (manual_tax_amounts, rate, line_currency_value) = {
            let base_line = req_object(&base_lines[base_line_index], "base_line")?;
            let manual_tax_amounts = req_value(base_line, "manual_tax_amounts")?.clone();
            let manual_tax_amounts = manual_tax_amounts
                .as_object()
                .filter(|_| manual_tax_amounts.is_truthy())
                .cloned();
            let rate = req_f64(base_line, "rate")?;
            let line_currency_value = req_value(base_line, "currency_id")?.clone();
            (manual_tax_amounts, rate, line_currency_value)
        };
        let line_currency = currency_recs(recs, &line_currency_value);
        for (suffix, currency) in [("_currency", line_currency.clone()), ("", company_currency.clone())] {
            let total_field = format!("total_excluded{suffix}");
            let manual_field = format!("manual_{total_field}");
            let manual_value = {
                let base_line = req_object(&base_lines[base_line_index], "base_line")?;
                let value = req_value(base_line, &manual_field)?;
                if !value.is_null() {
                    Some(value.clone())
                } else {
                    None
                }
            };
            if let Some(manual) = manual_value {
                {
                    let tax_details = tax_details_mut(req_object_mut(&mut base_lines[base_line_index], "base_line")?)?;
                    tax_details.insert(total_field.clone(), manual.clone());
                    if suffix == "_currency" && rate != 0.0 {
                        let manual_amount = f64_of(&manual, &manual_field)?;
                        let rounded = currency_round(&company_currency, manual_amount / rate).await?;
                        tax_details.insert("total_excluded".to_string(), Value::from(rounded));
                    }
                }
            }

            let taxes_count = taxes_data_of(req_object(&base_lines[base_line_index], "base_line")?)?.len();
            for tax_data_index in 0..taxes_count {
                let (tax_id_str, reverse_charge_sign) = {
                    let taxes_data = taxes_data_of(req_object(&base_lines[base_line_index], "base_line")?)?;
                    let tax_data = req_object(
                        taxes_data
                            .get(tax_data_index)
                            .ok_or_else(|| OdooError::internal(format!("IndexError: taxes_data[{tax_data_index}]")))?,
                        "taxes_data entry",
                    )?;
                    let tax_id_str = req_value(tax_data, "tax")?.to_string();
                    let reverse_charge_sign = if req_value(tax_data, "is_reverse_charge")?.is_truthy() {
                        -1.0
                    } else {
                        1.0
                    };
                    (tax_id_str, reverse_charge_sign)
                };
                // `manual_tax_amounts and manual_tax_amounts.get(str(tax.id)) or {}`
                let current_manual_tax_amounts: Object = manual_tax_amounts
                    .as_ref()
                    .and_then(|manual| manual.get(&tax_id_str))
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                for (prefix, factor) in [("base", 1.0), ("tax", reverse_charge_sign)] {
                    let field = format!("{prefix}_amount{suffix}");
                    if current_manual_tax_amounts.contains_key(&field) {
                        let manual_amount = req_f64(&current_manual_tax_amounts, &field)?;
                        let rounded = currency_round(&currency, factor * manual_amount).await?;
                        {
                            let taxes_data = taxes_data_mut(req_object_mut(&mut base_lines[base_line_index], "base_line")?)?;
                            let tax_data = req_object_mut(
                                taxes_data
                                    .get_mut(tax_data_index)
                                    .ok_or_else(|| OdooError::internal(format!("IndexError: taxes_data[{tax_data_index}]")))?,
                                "taxes_data entry",
                            )?;
                            tax_data.insert(field.clone(), Value::from(rounded));
                        }
                        if suffix == "_currency" && rate != 0.0 {
                            let divided = currency_round(&company_currency, rounded / rate).await?;
                            let local_field = format!("{prefix}_amount");
                            let taxes_data = taxes_data_mut(req_object_mut(&mut base_lines[base_line_index], "base_line")?)?;
                            let tax_data = req_object_mut(
                                taxes_data
                                    .get_mut(tax_data_index)
                                    .ok_or_else(|| OdooError::internal(format!("IndexError: taxes_data[{tax_data_index}]")))?,
                                "taxes_data entry",
                            )?;
                            tax_data.insert(local_field, Value::from(divided));
                        }
                    }
                }
            }
        }
    }

    // Compute 'total_included' & add 'delta_total_excluded'.
    for base_line_index in 0..base_lines.len() {
        for suffix in ["_currency", ""] {
            {
                let tax_details = tax_details_mut(req_object_mut(&mut base_lines[base_line_index], "base_line")?)?;
                tax_details.insert(format!("delta_total_excluded{suffix}"), Value::from(0.0));
                let total_excluded = req_f64(tax_details, &format!("total_excluded{suffix}"))?;
                tax_details.insert(format!("total_included{suffix}"), Value::from(total_excluded));
            }
            let taxes_count = taxes_data_of(req_object(&base_lines[base_line_index], "base_line")?)?.len();
            for tax_data_index in 0..taxes_count {
                let tax_amount = {
                    let taxes_data = taxes_data_of(req_object(&base_lines[base_line_index], "base_line")?)?;
                    let tax_data = req_object(
                        taxes_data
                            .get(tax_data_index)
                            .ok_or_else(|| OdooError::internal(format!("IndexError: taxes_data[{tax_data_index}]")))?,
                        "taxes_data entry",
                    )?;
                    req_f64(tax_data, &format!("tax_amount{suffix}"))?
                };
                let tax_details = tax_details_mut(req_object_mut(&mut base_lines[base_line_index], "base_line")?)?;
                let total_included = req_f64(tax_details, &format!("total_included{suffix}"))?;
                tax_details.insert(format!("total_included{suffix}"), Value::from(total_included + tax_amount));
            }
        }
    }

    round_tax_details_tax_amounts(recs, base_lines, company, "mixed").await?;
    round_tax_details_base_lines(recs, base_lines, company, "mixed").await?;
    round_tax_details_tax_amounts_from_tax_lines(recs, base_lines, company, tax_lines).await?;
    Ok(())
}

method! {
    /// `_round_base_lines_tax_details(self, base_lines, company,
    /// tax_lines=None)` — `@api.model` (account_tax.py:2223). Mirror of the
    /// same method in account_tax.js. PLZ KEEP BOTH METHODS CONSISTENT WITH
    /// EACH OTHERS.
    ///
    /// Let's take an example using round globally. Suppose two lines:
    /// l1: price_unit = 21.53, tax = 21% incl; l2: same. The
    /// raw_total_excluded is computed as 21.53 / 1.21 = 17.79338843; the
    /// total_excluded as round(17.79338843) = 17.79; the delta_base_amount
    /// is computed as 35.59 - 17.79 - 17.79 = 0.01 and will be added on l1.
    ///
    /// :param tax_lines: An optional list of tax lines; if specified, the tax
    ///                   amounts will be computed based on those existing tax
    ///                   lines. It's used to keep the manual tax amounts set
    ///                   by the user.
    /// :return: The updated base lines (Python mutates them in place).
    pub async fn _round_base_lines_tax_details(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let base_lines: Value = p.get("base_lines", Value::Bool(false))?;
        let company_value: Value = p.get("company", Value::Bool(false))?;
        let tax_lines: Value = p.get("tax_lines", Value::Bool(false))?;
        p.done()?;
        let company = recs.model("res.company").browse(ids_of_value(&company_value));
        let mut lines = base_lines.as_slice().map(|items| items.to_vec()).unwrap_or_default();
        round_base_lines_tax_details(recs, &mut lines, &company, &tax_lines).await?;
        Ok(Ret::Value(Value::from_vec(lines)))
    }
}
