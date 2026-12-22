//! The EDI helpers of `odoo/addons/account/models/account_tax.py` lines
//! 4381-4539 (unit account-mdl-account_tax_4): `_get_delta_amount_to_reach_target`,
//! `_round_raw_total_excluded` and `_get_gross_total_without_tax`.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::method::Params;
use odoo_orm::prelude::*;
use odoo_tools::float_utils::RoundingMethod;
use odoo_tools::float_utils::float_round;

use super::util;

// ---------------------------------------------------------------------------
// `_get_delta_amount_to_reach_target` (account_tax.py:4381-4427)
// ---------------------------------------------------------------------------

method! {
    /// `_get_delta_amount_to_reach_target(target_amount, target_currency, raw_current_amount, raw_current_amount_precision_digits, target_amount_precision_digits=None)`:
    /// get the minimum missing amount having 'raw_current_amount_precision_digits' as precision
    /// to be added to 'raw_current_amount' to give 'target_amount' after rounding using 'target_currency'.
    ///
    /// :param target_amount:                       The amount to reach after rounding the raw amount using 'target_currency'.
    /// :param target_currency:                     The currency used to round 'target_amount'.
    /// :param raw_current_amount:                  The raw amount that needs to reach 'target_amount'.
    /// :param raw_current_amount_precision_digits: The precision of the delta returned by this method.
    /// :return:
    ///     Suppose 'raw_current_amount' is expressed with 'raw_current_amount_precision_digits'.
    ///     Then, the delta returned by this method will be expressed with 'raw_current_amount_precision_digits'
    ///     such as target_currency.round(raw_current_amount + delta) == target_amount
    ///     (account_tax.py:4381)
    pub(crate) async fn _get_delta_amount_to_reach_target(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let target_amount: f64 = util::required(&mut p, "target_amount")?;
        let target_currency: Value = util::required(&mut p, "target_currency")?;
        let raw_current_amount: f64 = util::required(&mut p, "raw_current_amount")?;
        let raw_current_amount_precision_digits: i64 = util::required(&mut p, "raw_current_amount_precision_digits")?;
        let target_amount_precision_digits: Option<i64> = p.opt("target_amount_precision_digits")?;
        p.done()?;
        Ok(Value::from(
            get_delta_amount_to_reach_target(
                recs,
                target_amount,
                &target_currency,
                raw_current_amount,
                raw_current_amount_precision_digits,
                target_amount_precision_digits,
            )
            .await?,
        )
        .into())
    }
}

/// The body of `_get_delta_amount_to_reach_target`. `float_round` keeps the
/// Python default rounding method (HALF-UP).
pub(crate) async fn get_delta_amount_to_reach_target(
    recs: &Records,
    target_amount: f64,
    target_currency: &Value,
    raw_current_amount: f64,
    raw_current_amount_precision_digits: i64,
    target_amount_precision_digits: Option<i64>,
) -> OdooResult<f64> {
    let target_amount_sign: f64 = if target_amount < 0.0 { -1.0 } else { 1.0 };
    // raw_current_amount_rounding = math.pow(10, -raw_current_amount_precision_digits)
    let raw_current_amount_rounding = 10f64.powi(-raw_current_amount_precision_digits as i32);
    // if target_currency: target_amount_rounding = target_currency.rounding
    // else: target_amount_rounding = math.pow(10, -target_amount_precision_digits)
    let target_amount_rounding = if target_currency.is_truthy() {
        util::currency_rounding(recs, target_currency).await?
    } else {
        10f64.powi(
            -(target_amount_precision_digits
                .ok_or_else(|| OdooError::internal("bad operand type for unary -: None"))? as i32),
        )
    };
    let precision_digits = Some(raw_current_amount_precision_digits);
    // tolerance_bounds = (
    //     float_round(abs(target_amount) + (target_amount_rounding / 2) - raw_current_amount_rounding,
    //                 precision_digits=raw_current_amount_precision_digits),
    //     float_round(abs(target_amount) - (target_amount_rounding / 2),
    //                 precision_digits=raw_current_amount_precision_digits),
    // )
    let tolerance_bound_0 = float_round(
        target_amount.abs() + (target_amount_rounding / 2.0) - raw_current_amount_rounding,
        precision_digits,
        None,
        RoundingMethod::HalfUp,
    )?;
    let tolerance_bound_1 = float_round(
        target_amount.abs() - (target_amount_rounding / 2.0),
        precision_digits,
        None,
        RoundingMethod::HalfUp,
    )?;

    let signed_raw_current_amount = target_amount_sign * raw_current_amount;
    let delta_raw_amount = if signed_raw_current_amount > tolerance_bound_0 {
        tolerance_bound_0 - signed_raw_current_amount
    } else if signed_raw_current_amount < tolerance_bound_1 {
        tolerance_bound_1 - signed_raw_current_amount
    } else {
        return Ok(0.0);
    };

    float_round(target_amount_sign * delta_raw_amount, precision_digits, None, RoundingMethod::HalfUp)
}

// ---------------------------------------------------------------------------
// `_round_raw_total_excluded` (account_tax.py:4429-4499)
// ---------------------------------------------------------------------------

method! {
    /// `_round_raw_total_excluded(base_lines, company, precision_digits=6, apply_strict_tolerance=False, in_foreign_currency=True)`:
    /// round 'raw_total_excluded[_currency]' according 'precision_digits'.
    ///
    /// :param base_lines:              A list of python dictionaries created using the '_prepare_base_line_for_taxes_computation' method.
    /// :param company:                 The company owning the base lines.
    /// :param precision_digits:        The precision to be used to round.
    /// :param apply_strict_tolerance:  A flag ensuring a strict equality between rounded and raw amounts such as
    ///                                     ROUND(SUM(raw_total_excluded FOREACH base_line), precision_digits)
    ///                                     and SUM(total_excluded FOREACH base_line)
    ///                                 If specified, the difference will be spread into the raw amounts to satisfy the equality.
    /// :param in_foreign_currency:     True if to be applied on amounts expressed in foreign currency,
    ///                                 False for amounts expressed in company currency.
    ///     (account_tax.py:4429)
    pub(crate) async fn _round_raw_total_excluded(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut base_lines: Vec<Value> = util::required(&mut p, "base_lines")?;
        let company: Value = util::required(&mut p, "company")?;
        let precision_digits: i64 = p.get("precision_digits", 6)?;
        let apply_strict_tolerance: bool = p.get("apply_strict_tolerance", false)?;
        let in_foreign_currency: bool = p.get("in_foreign_currency", true)?;
        p.done()?;
        round_raw_total_excluded(
            recs,
            &mut base_lines,
            &company,
            precision_digits,
            apply_strict_tolerance,
            in_foreign_currency,
        )
        .await?;
        // The Python mutates the base lines in place and returns None; the
        // port returns the mutated list (the mutator convention).
        Ok(Value::from_vec(base_lines).into())
    }
}

/// The body of `_round_raw_total_excluded`: mutates the base lines in place,
/// like the Python.
pub(crate) async fn round_raw_total_excluded(
    recs: &Records,
    base_lines: &mut [Value],
    company: &Value,
    precision_digits: i64,
    apply_strict_tolerance: bool,
    in_foreign_currency: bool,
) -> OdooResult<()> {
    if base_lines.is_empty() {
        return Ok(());
    }

    // suffix_currency = base_lines[0]['currency_id'] if in_foreign_currency else company.currency_id
    let suffix_currency = if in_foreign_currency {
        util::req(util::as_obj(&base_lines[0])?, "currency_id")?
    } else {
        util::company_currency(recs, company).await?
    };
    let suffix = if in_foreign_currency { "_currency" } else { "" };
    let raw_field = format!("raw_total_excluded{suffix}");

    for base_line in base_lines.iter_mut() {
        // tax_details[raw_field] = float_round(tax_details[raw_field], precision_digits=precision_digits)
        let raw_total_excluded = util::req_float(
            util::as_obj(&util::req(util::as_obj(base_line)?, "tax_details")?)?,
            &raw_field,
        )?;
        let rounded = float_round(raw_total_excluded, Some(precision_digits), None, RoundingMethod::HalfUp)?;
        let bl = util::as_obj_mut(base_line)?;
        let tax_details = bl
            .get_mut("tax_details")
            .and_then(Value::as_object_mut)
            .ok_or_else(|| OdooError::internal("base line has no 'tax_details' dict"))?;
        tax_details.insert(raw_field.clone(), Value::from(rounded));
    }

    // Tolerance.
    if !apply_strict_tolerance {
        return Ok(());
    }

    // def grouping_function(base_line, tax_data): return True
    let values_per_grouping_key =
        util::aggregate_values_per_grouping_key(recs, base_lines, util::AggregateGrouping::Total).await?;
    // expected_total_excluded = sum(values[f'total_excluded{suffix}'] for values in values_per_grouping_key.values())
    let expected_total_excluded = values_per_grouping_key
        .iter()
        .map(|(_, values)| util::req_float(values, &format!("total_excluded{suffix}")))
        .sum::<OdooResult<f64>>()?;
    // current_raw_total_excluded = sum(base_line['tax_details'][raw_field] for base_line in base_lines)
    let current_raw_total_excluded = base_lines
        .iter()
        .map(|base_line| {
            util::req_float(
                util::as_obj(&util::req(util::as_obj(base_line)?, "tax_details")?)?,
                &raw_field,
            )
        })
        .sum::<OdooResult<f64>>()?;

    let delta_raw_amount = get_delta_amount_to_reach_target(
        recs,
        expected_total_excluded,
        &suffix_currency,
        current_raw_total_excluded,
        precision_digits,
        None,
    )
    .await?;
    // target_factors = [{'factor': base_line['tax_details'][raw_field], 'base_line': base_line} ...]
    // — the Python dicts alias the base lines; only 'factor' is read by the
    // distribution, so the port keeps the positions and mutates them directly.
    let mut targets: Vec<(usize, f64)> = Vec::new();
    for (position, base_line) in base_lines.iter().enumerate() {
        let factor = util::req_float(
            util::as_obj(&util::req(util::as_obj(base_line)?, "tax_details")?)?,
            &raw_field,
        )?;
        targets.push((position, factor));
    }
    let target_factors: Vec<Value> = targets
        .iter()
        .map(|(_, factor)| v!({"factor": Value::from(*factor)}))
        .collect();
    let amounts_to_distribute = util::value_list(
        &util::call_value(
            recs,
            "_distribute_delta_amount_smoothly",
            &[],
            &vals! {
                "precision_digits": Value::Int(precision_digits),
                "delta_amount": Value::from(delta_raw_amount),
                "target_factors": Value::from_vec(target_factors),
            },
        )
        .await?,
    )?;
    for (j, amount_to_distribute) in amounts_to_distribute.iter().enumerate() {
        let Some(&(position, _)) = targets.get(j) else {
            break;
        };
        let amount = amount_to_distribute
            .to_f64()
            .ok_or_else(|| OdooError::internal("expected a float amount to distribute"))?;
        let bl = util::as_obj_mut(&mut base_lines[position])?;
        let tax_details = bl
            .get_mut("tax_details")
            .and_then(Value::as_object_mut)
            .ok_or_else(|| OdooError::internal("base line has no 'tax_details' dict"))?;
        let current = util::req_float(tax_details, &raw_field)?;
        tax_details.insert(raw_field.clone(), Value::from(current + amount));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// `_get_gross_total_without_tax` (account_tax.py:4501-4539)
// ---------------------------------------------------------------------------

method! {
    /// `_get_gross_total_without_tax(base_line, company, in_foreign_currency=True, account_discount_base_lines=False, precision_digits=None)`:
    /// infer the gross total without tax from the base line.
    ///
    /// :param base_line:                   A base line (see '_prepare_base_line_for_taxes_computation').
    /// :param company:                     The company owning the base line.
    /// :param in_foreign_currency:         True if to be applied on amounts expressed in foreign currency,
    ///                                     False for amounts expressed in company currency.
    /// :param account_discount_base_lines: Account the distributed global discount in 'discount_base_lines'
    ///                                     using '_dispatch_global_discount_lines' in 'raw_discount_amount'.
    /// :param precision_digits:            The precision to be used to round.
    /// :return:                            The gross total without tax.
    ///     (account_tax.py:4501)
    pub(crate) async fn _get_gross_total_without_tax(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let base_line: Value = util::required(&mut p, "base_line")?;
        let _company: Value = util::required(&mut p, "company")?;
        let in_foreign_currency: bool = p.get("in_foreign_currency", true)?;
        let account_discount_base_lines: bool = p.get("account_discount_base_lines", false)?;
        let precision_digits: Option<i64> = p.opt("precision_digits")?;
        p.done()?;
        Ok(Value::from(
            get_gross_total_without_tax(
                &base_line,
                in_foreign_currency,
                account_discount_base_lines,
                precision_digits,
            )?,
        )
        .into())
    }
}

/// The body of `_get_gross_total_without_tax` (the Python does not use `self`
/// nor the cursor, so the port is synchronous).
pub(crate) fn get_gross_total_without_tax(
    base_line: &Value,
    in_foreign_currency: bool,
    account_discount_base_lines: bool,
    precision_digits: Option<i64>,
) -> OdooResult<f64> {
    let suffix = if in_foreign_currency { "_currency" } else { "" };

    let bl = util::as_obj(base_line)?;
    let tax_details_value = util::req(bl, "tax_details")?;
    let tax_details = util::as_obj(&tax_details_value)?;
    let raw_field = format!("raw_total_excluded{suffix}");
    let mut raw_total_excluded = util::req_float(tax_details, &raw_field)?;

    // The distributed global discount is part of 'raw_total_excluded' but is not affected by the line discount.
    // It has to be removed before reverting the line discount.
    if account_discount_base_lines {
        // raw_total_excluded -= sum(
        //     discount_base_line['tax_details'][f'raw_total_excluded{suffix}']
        //     for discount_base_line in base_line.get('discount_base_lines', []))
        let discount_base_lines = match util::opt(bl, "discount_base_lines") {
            Some(lines) if lines.is_truthy() => util::value_list(&lines)?,
            _ => Vec::new(),
        };
        for discount_base_line in &discount_base_lines {
            raw_total_excluded -= util::req_float(
                util::as_obj(&util::req(util::as_obj(discount_base_line)?, "tax_details")?)?,
                &raw_field,
            )?;
        }
    }

    // discount_factor = 1 - (base_line['discount'] / 100.0)
    let discount_factor = 1.0 - (util::req_float(bl, "discount")? / 100.0);
    let raw_gross_total_excluded = if discount_factor != 0.0 {
        raw_total_excluded / discount_factor
    } else if in_foreign_currency {
        util::req_float(bl, "price_unit")? * util::req_float(bl, "quantity")?
    } else if util::req_float(bl, "rate")? != 0.0 {
        util::req_float(bl, "price_unit")? * util::req_float(bl, "quantity")? / util::req_float(bl, "rate")?
    } else {
        0.0
    };

    if let Some(precision_digits) = precision_digits {
        return float_round(raw_gross_total_excluded, Some(precision_digits), None, RoundingMethod::HalfUp);
    }
    Ok(raw_gross_total_excluded)
}
