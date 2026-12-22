//! The splitting helpers of `odoo/addons/account/models/account_tax.py`
//! lines 3303-3466 (unit account-mdl-account_tax_4): `_split_tax_data`,
//! `_split_tax_details` and `_split_base_line`.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::method::Params;
use odoo_orm::prelude::*;

use super::util;

// ---------------------------------------------------------------------------
// `_split_tax_data` (account_tax.py:3303-3357)
// ---------------------------------------------------------------------------

method! {
    /// `_split_tax_data(base_line, tax_data, company, target_factors)`: split
    /// a 'tax_data' in pieces according the factors passed as parameter.
    /// This method makes sure no amount is lost or gained during the process.
    ///
    /// [!] Mirror of the same method in account_tax.js.
    /// PLZ KEEP BOTH METHODS CONSISTENT WITH EACH OTHERS.
    ///
    /// :param base_line:       A base line.
    /// :param tax_data:        The 'tax_data' to split.
    /// :param company:         The company owning the base lines.
    /// :param target_factors:  A list of dictionary containing at least 'factor' being the weight
    ///                         defining how much delta will be allocated to this factor.
    /// :return                 A list of 'tax_data' having the same size as 'target_factors'.
    ///     (account_tax.py:3303)
    pub(crate) async fn _split_tax_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let base_line: Value = util::required(&mut p, "base_line")?;
        let tax_data: Value = util::required(&mut p, "tax_data")?;
        let company: Value = util::required(&mut p, "company")?;
        let target_factors: Value = util::required(&mut p, "target_factors")?;
        p.done()?;
        Ok(Value::from_vec(
            split_tax_data(recs, &base_line, &tax_data, &company, &target_factors).await?,
        )
        .into())
    }
}

/// The body of `_split_tax_data`: returns the new tax data list.
pub(crate) async fn split_tax_data(
    recs: &Records,
    base_line: &Value,
    tax_data: &Value,
    company: &Value,
    target_factors: &Value,
) -> OdooResult<Vec<Value>> {
    let currency = util::req(util::as_obj(base_line)?, "currency_id")?;
    let td = util::as_obj(tax_data)?;

    // factors = self._normalize_target_factors(target_factors)['plus_factors']
    let normalize = util::call_value(
        recs,
        "_normalize_target_factors",
        &[target_factors.clone()],
        &Object::new(),
    )
    .await?;
    let plus_factors = util::req_list(util::as_obj(&normalize)?, "plus_factors")?;

    // new_taxes_data = [None] * len(factors) — the entries are indexed by the
    // original position of the factor.
    let mut new_taxes_data: Vec<Option<Value>> = vec![None; plus_factors.len()];
    // Distribution of raw amounts.
    for pair in &plus_factors {
        let (index, factor) = util::index_factor(pair)?;
        if index >= new_taxes_data.len() {
            return Err(OdooError::internal("list assignment index out of range"));
        }
        // new_taxes_data[index] = {**tax_data, 'raw_tax_amount_currency': factor * ..., ...}
        let mut new_tax_data = tax_data.clone();
        for field in
            ["raw_tax_amount_currency", "raw_tax_amount", "raw_base_amount_currency", "raw_base_amount"]
        {
            util::set_field(
                &mut new_tax_data,
                field,
                Value::from(factor * util::req_float(td, field)?),
            )?;
        }
        new_taxes_data[index] = Some(new_tax_data);
    }
    let mut new_taxes_data: Vec<Value> = new_taxes_data
        .into_iter()
        .map(|entry| entry.ok_or_else(|| OdooError::internal("unset tax data after the split")))
        .collect::<OdooResult<Vec<_>>>()?;

    // Distribution of rounded amounts.
    // new_target_factors = [{'factor': target_factor['factor'], 'tax_data': new_tax_data} ...]
    // — the 'tax_data' key aliases new_taxes_data[j]; only 'factor' is read
    // by _distribute_delta_amount_smoothly, so the port passes the factors
    // alone and mutates new_taxes_data[j] by position.
    let target_factors_items = util::value_list(target_factors)?;
    let mut new_target_factors: Vec<Value> = Vec::new();
    for target_factor in target_factors_items.iter().take(new_taxes_data.len()) {
        new_target_factors.push(v!({"factor": util::req_float(util::as_obj(target_factor)?, "factor")?}));
    }

    // for delta_currency_indicator, delta_currency in (('_currency', currency), ('', company.currency_id)):
    let company_currency = util::company_currency(recs, company).await?;
    for (delta_currency_indicator, delta_currency) in
        [("_currency", currency.clone()), ("", company_currency)]
    {
        for prefix in ["tax", "base"] {
            let field = format!("{prefix}_amount{delta_currency_indicator}");
            // amounts_to_distribute = self._distribute_delta_amount_smoothly(
            //     precision_digits=delta_currency.decimal_places,
            //     delta_amount=tax_data[field],
            //     target_factors=new_target_factors,
            // )
            let precision_digits = util::currency_decimal_places(recs, &delta_currency).await?;
            let delta_amount = util::req_float(td, &field)?;
            let amounts_to_distribute = util::value_list(
                &util::call_value(
                    recs,
                    "_distribute_delta_amount_smoothly",
                    &[],
                    &vals! {
                        "precision_digits": Value::Int(precision_digits),
                        "delta_amount": Value::from(delta_amount),
                        "target_factors": Value::from_vec(new_target_factors.clone()),
                    },
                )
                .await?,
            )?;
            for (j, amount_to_distribute) in amounts_to_distribute.iter().enumerate() {
                if j >= new_taxes_data.len() {
                    break;
                }
                // new_tax_data = target_factor['tax_data']; new_tax_data[field] = amount_to_distribute
                let amount = amount_to_distribute
                    .to_f64()
                    .ok_or_else(|| OdooError::internal("expected a float amount to distribute"))?;
                util::set_field(&mut new_taxes_data[j], &field, Value::from(amount))?;
            }
        }
    }
    Ok(new_taxes_data)
}

// ---------------------------------------------------------------------------
// `_split_tax_details` (account_tax.py:3359-3431)
// ---------------------------------------------------------------------------

method! {
    /// `_split_tax_details(base_line, company, target_factors)`: split the
    /// 'tax_details' in pieces according the factors passed as parameter.
    /// This method makes sure no amount is lost or gained during the process.
    ///
    /// [!] Mirror of the same method in account_tax.js.
    /// PLZ KEEP BOTH METHODS CONSISTENT WITH EACH OTHERS.
    ///
    /// :param base_line:       A base line.
    /// :param company:         The company owning the base lines.
    /// :param target_factors:  A list of dictionary containing at least 'factor' being the weight
    ///                         defining how much delta will be allocated to this factor.
    /// :return                 A list of 'tax_details' having the same size as 'target_factors'.
    ///     (account_tax.py:3359)
    pub(crate) async fn _split_tax_details(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let base_line: Value = util::required(&mut p, "base_line")?;
        let company: Value = util::required(&mut p, "company")?;
        let target_factors: Value = util::required(&mut p, "target_factors")?;
        p.done()?;
        Ok(Value::from_vec(
            split_tax_details(recs, &base_line, &company, &target_factors).await?,
        )
        .into())
    }
}

/// The body of `_split_tax_details`: returns the new tax details list.
pub(crate) async fn split_tax_details(
    recs: &Records,
    base_line: &Value,
    company: &Value,
    target_factors: &Value,
) -> OdooResult<Vec<Value>> {
    let currency = util::req(util::as_obj(base_line)?, "currency_id")?;
    let tax_details_value = util::req(util::as_obj(base_line)?, "tax_details")?;
    let tax_details = util::as_obj(&tax_details_value)?;

    // factors = self._normalize_target_factors(target_factors)['plus_factors']
    let normalize = util::call_value(
        recs,
        "_normalize_target_factors",
        &[target_factors.clone()],
        &Object::new(),
    )
    .await?;
    let plus_factors = util::req_list(util::as_obj(&normalize)?, "plus_factors")?;

    // new_tax_details_list = [None] * len(factors)
    let mut new_tax_details_list: Vec<Option<Value>> = vec![None; plus_factors.len()];
    // Distribution of raw amounts.
    for pair in &plus_factors {
        let (index, factor) = util::index_factor(pair)?;
        if index >= new_tax_details_list.len() {
            return Err(OdooError::internal("list assignment index out of range"));
        }
        let new_tax_details = vals! {
            "raw_total_excluded_currency": Value::from(factor * util::req_float(tax_details, "raw_total_excluded_currency")?),
            "raw_total_excluded": Value::from(factor * util::req_float(tax_details, "raw_total_excluded")?),
            "raw_total_included_currency": Value::from(factor * util::req_float(tax_details, "raw_total_included_currency")?),
            "raw_total_included": Value::from(factor * util::req_float(tax_details, "raw_total_included")?),
            "delta_total_excluded_currency": Value::from(0.0),
            "delta_total_excluded": Value::from(0.0),
            "taxes_data": v!([]),
        };
        new_tax_details_list[index] = Some(Value::Object(new_tax_details));
    }
    let mut new_tax_details_list: Vec<Value> = new_tax_details_list
        .into_iter()
        .map(|entry| entry.ok_or_else(|| OdooError::internal("unset tax details after the split")))
        .collect::<OdooResult<Vec<_>>>()?;

    // Manage 'taxes_data'.
    for tax_data in util::req_list(tax_details, "taxes_data")? {
        let new_taxes_data = split_tax_data(recs, base_line, &tax_data, company, target_factors).await?;
        for (new_tax_details, new_tax_data) in
            new_tax_details_list.iter_mut().zip(new_taxes_data.into_iter())
        {
            // new_tax_details['taxes_data'].append(new_tax_data)
            let taxes_data = util::req_list(util::as_obj(new_tax_details)?, "taxes_data")?;
            let mut taxes_data = taxes_data;
            taxes_data.push(new_tax_data);
            util::set_field(new_tax_details, "taxes_data", Value::from_vec(taxes_data))?;
        }
    }

    // Distribution of rounded amounts. The Python dicts of `new_target_factors`
    // carry the 'tax_details' alias; only 'factor' is read by the distribution,
    // so the port mutates `new_tax_details_list` by position.
    let company_currency = util::company_currency(recs, company).await?;
    for (delta_currency_indicator, delta_currency) in
        [("_currency", currency.clone()), ("", company_currency)]
    {
        let mut new_target_factors: Vec<Value> = Vec::new();
        for new_tax_details in &new_tax_details_list {
            new_target_factors.push(v!({"factor": util::req_float(
                util::as_obj(new_tax_details)?,
                &format!("raw_total_excluded{delta_currency_indicator}"),
            )?}));
        }
        let field = format!("total_excluded{delta_currency_indicator}");
        let delta_amount = util::req_float(tax_details, &field)?;
        let precision_digits = util::currency_decimal_places(recs, &delta_currency).await?;
        let amounts_to_distribute = util::value_list(
            &util::call_value(
                recs,
                "_distribute_delta_amount_smoothly",
                &[],
                &vals! {
                    "precision_digits": Value::Int(precision_digits),
                    "delta_amount": Value::from(delta_amount),
                    "target_factors": Value::from_vec(new_target_factors.clone()),
                },
            )
            .await?,
        )?;
        for (j, amount_to_distribute) in amounts_to_distribute.iter().enumerate() {
            if j >= new_tax_details_list.len() {
                break;
            }
            let amount = amount_to_distribute
                .to_f64()
                .ok_or_else(|| OdooError::internal("expected a float amount to distribute"))?;
            util::set_field(&mut new_tax_details_list[j], &field, Value::from(amount))?;
        }
    }

    // Manage 'total_included'.
    for new_tax_details in new_tax_details_list.iter_mut() {
        for delta_currency_indicator in ["_currency", ""] {
            let excluded = util::req_float(
                util::as_obj(new_tax_details)?,
                &format!("total_excluded{delta_currency_indicator}"),
            )?;
            let tax_amounts: f64 = util::req_list(
                util::as_obj(new_tax_details)?,
                "taxes_data",
            )?
            .iter()
            .map(|new_tax_data| {
                util::req_float(
                    util::as_obj(new_tax_data)?,
                    &format!("tax_amount{delta_currency_indicator}"),
                )
            })
            .sum::<OdooResult<f64>>()?;
            util::set_field(
                new_tax_details,
                &format!("total_included{delta_currency_indicator}"),
                Value::from(excluded + tax_amounts),
            )?;
        }
    }
    Ok(new_tax_details_list)
}

// ---------------------------------------------------------------------------
// `_split_base_line` (account_tax.py:3433-3466)
// ---------------------------------------------------------------------------

method! {
    /// `_split_base_line(base_line, company, target_factors, populate_function=None)`:
    /// split a base lines into multiple ones. When computing taxes, the results should be
    /// exactly the same with a single base_line or after the split.
    ///
    /// [!] Mirror of the same method in account_tax.js.
    /// PLZ KEEP BOTH METHODS CONSISTENT WITH EACH OTHERS.
    ///
    /// :param base_line:           A base line.
    /// :param company:             The company owning the base line.
    /// :param target_factors:      A list of dictionary containing at least 'factor' being the weight
    ///                             defining how much delta will be allocated to this factor.
    /// :param populate_function:   An optional method to change the parameter of '_prepare_base_line_for_taxes_computation'
    ///                             when creating the new base lines from the one passed as parameter. This method takes
    ///                             the same parameter as '_prepare_base_line_for_taxes_computation'.
    /// :return:                    A list of base lines.
    ///     (account_tax.py:3433)
    pub(crate) async fn _split_base_line(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let base_line: Value = util::required(&mut p, "base_line")?;
        let company: Value = util::required(&mut p, "company")?;
        let target_factors: Value = util::required(&mut p, "target_factors")?;
        let populate_function: Value = p.get("populate_function", Value::Bool(false))?;
        p.done()?;
        // `populate_function` is a Python callable: it cannot travel through
        // the dynamic-call convention, only `None` is accepted here.
        let populate_function = if populate_function.is_truthy() {
            todo!(
                "TODO(port): account_tax.py:3464 the callable populate_function cannot travel through \
                 the dynamic-call convention (needs a callable convention with the caller units)"
            );
        } else {
            None
        };
        Ok(Value::from_vec(
            split_base_line(recs, &base_line, &company, &target_factors, populate_function).await?,
        )
        .into())
    }
}

/// The body of `_split_base_line`: returns the new base lines.
pub(crate) async fn split_base_line(
    recs: &Records,
    base_line: &Value,
    company: &Value,
    target_factors: &Value,
    populate_function: Option<util::UserPopulate<'_>>,
) -> OdooResult<Vec<Value>> {
    // factors = self._normalize_target_factors(target_factors)['plus_factors']
    let normalize = util::call_value(
        recs,
        "_normalize_target_factors",
        &[target_factors.clone()],
        &Object::new(),
    )
    .await?;
    let plus_factors = util::req_list(util::as_obj(&normalize)?, "plus_factors")?;
    let target_factors_items = util::value_list(target_factors)?;

    // Split 'tax_details'.
    let new_tax_details_list = split_tax_details(recs, base_line, company, target_factors).await?;

    // Split 'base_line'.
    let mut new_base_lines: Vec<Option<Value>> = vec![None; plus_factors.len()];
    for pair in &plus_factors {
        let (index, factor) = util::index_factor(pair)?;
        if index >= new_base_lines.len() || index >= target_factors_items.len() {
            return Err(OdooError::internal("list index out of range"));
        }
        let new_tax_details = &new_tax_details_list[index];
        let target_factor = &target_factors_items[index];
        // kwargs = {'price_unit': factor * base_line['price_unit'], 'tax_details': new_tax_details}
        let mut kwargs = vals! {
            "price_unit": Value::from(factor * util::req_float(util::as_obj(base_line)?, "price_unit")?),
            "tax_details": new_tax_details.clone(),
        };
        if let Some(populate_function) = populate_function {
            populate_function(base_line, target_factor, &mut kwargs)?;
        }
        // new_base_lines[index] = self._prepare_base_line_for_taxes_computation(base_line, **kwargs)
        let new_base_line = util::call_value(
            recs,
            "_prepare_base_line_for_taxes_computation",
            &[base_line.clone()],
            &kwargs,
        )
        .await?;
        new_base_lines[index] = Some(new_base_line);
    }
    new_base_lines
        .into_iter()
        .map(|entry| entry.ok_or_else(|| OdooError::internal("unset base line after the split")))
        .collect()
}
