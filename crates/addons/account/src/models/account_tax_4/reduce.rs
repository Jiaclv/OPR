//! The base lines reduction helpers of
//! `odoo/addons/account/models/account_tax.py` lines 3468-3857 (unit
//! account-mdl-account_tax_4): `_reduce_base_lines_with_grouping_function`,
//! `_reduce_base_lines_to_target_amount`, `_partition_base_lines_taxes` and
//! `_prepare_discountable_base_lines`.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::method::Params;
use odoo_orm::prelude::*;

use super::helpers::merge_tax_details;
use super::util;

// ---------------------------------------------------------------------------
// `_reduce_base_lines_with_grouping_function` (account_tax.py:3468-3574)
// ---------------------------------------------------------------------------

method! {
    /// `_reduce_base_lines_with_grouping_function(base_lines, grouping_function=None, aggregate_function=None, filter_function=None, computation_key=None)`:
    /// create the new base lines that will get the discount.
    /// Since they no longer contain fixed taxes, we can remove the quantity and aggregate them depending on
    /// the grouping_function passed as parameter.
    ///
    /// [!] Mirror of the same method in account_tax.js.
    /// PLZ KEEP BOTH METHODS CONSISTENT WITH EACH OTHERS.
    ///
    /// :param base_lines:          The base lines to be aggregated.
    /// :param grouping_function:   An optional function taking a base line as parameter and returning a grouping key
    ///                             being the way the base lines will be aggregated all together.
    ///                             By default, the base lines will be aggregated by taxes.
    /// :param aggregate_function:  An optional function taking the 2 base lines as parameter to be aggregated together.
    /// :param filter_function:     An optional function taking the base line as parameter.
    ///                             If the method returns True, then the base line will be grouped.
    /// :param computation_key:     The computation_key to be set on the aggregated base_lines.
    /// :return:                    The base lines aggregated.
    ///     (account_tax.py:3468)
    pub(crate) async fn _reduce_base_lines_with_grouping_function(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let base_lines: Value = util::required(&mut p, "base_lines")?;
        let grouping_function: Value = p.get("grouping_function", Value::Bool(false))?;
        let aggregate_function: Value = p.get("aggregate_function", Value::Bool(false))?;
        let filter_function: Value = p.get("filter_function", Value::Bool(false))?;
        let computation_key: Value = p.get("computation_key", Value::Null)?;
        p.done()?;
        // The three functions are Python callables: they cannot travel through
        // the dynamic-call convention, only `None` is accepted here.
        if grouping_function.is_truthy() || aggregate_function.is_truthy() || filter_function.is_truthy() {
            todo!(
                "TODO(port): account_tax.py:3469 the callable grouping_function/aggregate_function/\
                 filter_function cannot travel through the dynamic-call convention (needs a \
                 callable convention with the caller units, e.g. point_of_sale)"
            );
        }
        Ok(Value::from_vec(
            reduce_base_lines_with_grouping_function(recs, &util::value_list(&base_lines)?, None, None, None, &computation_key)
                .await?,
        )
        .into())
    }
}

/// The body of `_reduce_base_lines_with_grouping_function`: returns the new
/// base lines. The optional Python callables are synchronous and operate on
/// the dict data; they cannot travel through the dynamic-call convention, so
/// the registered method only accepts `None` (see the `todo!` seam).
pub(crate) async fn reduce_base_lines_with_grouping_function(
    recs: &Records,
    base_lines: &[Value],
    grouping_function: Option<util::UserGrouping<'_>>,
    aggregate_function: Option<util::UserAggregate<'_>>,
    filter_function: Option<util::UserPredicate1<'_>>,
    computation_key: &Value,
) -> OdooResult<Vec<Value>> {
    // aggregated_base_lines_mapping: grouping key (frozendict) -> (target_base_line, [base_line, ...])
    // keyed by the canonical JSON of the key, in insertion order.
    let mut aggregated_base_lines_mapping: Vec<(String, (Value, Vec<Value>))> = Vec::new();
    // order_base_lines_mapping: ('line_without_group', base_line) | ('group', grouping_key)
    let mut order_base_lines_mapping: Vec<(&'static str, Value)> = Vec::new();

    for base_line in base_lines {
        let bl = util::as_obj(base_line)?;
        // has_to_be_grouped = filter_function is None or filter_function(base_line)
        let has_to_be_grouped = match filter_function {
            Some(filter_function) => filter_function(base_line)?,
            None => true,
        };
        if !has_to_be_grouped {
            order_base_lines_mapping.push(("line_without_group", base_line.clone()));
            continue;
        }

        // price_unit_after_discount = base_line['price_unit'] * (1 - (base_line['discount'] / 100.0))
        let price_unit_after_discount =
            util::req_float(bl, "price_unit")? * (1.0 - (util::req_float(bl, "discount")? / 100.0));
        // new_base_line = {**base_line, 'price_unit': base_line['quantity'] * price_unit_after_discount,
        //                  'quantity': 1.0, 'discount': 0.0}
        let mut new_base_line = base_line.clone();
        util::set_field(
            &mut new_base_line,
            "price_unit",
            Value::from(util::req_float(bl, "quantity")? * price_unit_after_discount),
        )?;
        util::set_field(&mut new_base_line, "quantity", Value::from(1.0))?;
        util::set_field(&mut new_base_line, "discount", Value::from(0.0))?;

        // grouping_key = {'tax_ids': new_base_line['tax_ids']}
        let mut grouping_key = vals! {
            "tax_ids": util::req(bl, "tax_ids")?,
        };
        if let Some(grouping_function) = grouping_function {
            // grouping_key.update(grouping_function(base_line))
            for (k, v) in grouping_function(base_line)? {
                grouping_key.insert(k, v);
            }
        }
        let grouping_key = Value::Object(grouping_key);
        let key = util::map_key(&grouping_key);

        // target_base_line, aggregated_base_lines = aggregated_base_lines_mapping.get(grouping_key, (None, None))
        // if target_base_line: — the stored dict is never empty, so the
        // truthiness test is the presence of the key
        let existing = aggregated_base_lines_mapping.iter().position(|(k, _)| *k == key);
        if let Some(position) = existing {
            let (target_base_line, aggregated_base_lines) = &mut aggregated_base_lines_mapping[position].1;
            // target_base_line['price_unit'] += new_base_line['price_unit']
            util::add_field(
                target_base_line,
                "price_unit",
                util::req_float(util::as_obj(&new_base_line)?, "price_unit")?,
            )?;
            // target_base_line['tax_details'] = self._merge_tax_details(
            //     tax_details_1=target_base_line['tax_details'],
            //     tax_details_2=base_line['tax_details'],
            // )
            let tax_details_1 = util::req(util::as_obj(target_base_line)?, "tax_details")?;
            let tax_details_2 = util::req(bl, "tax_details")?;
            let merged = merge_tax_details(recs, &tax_details_1, &tax_details_2).await?;
            util::set_field(target_base_line, "tax_details", Value::Object(merged))?;
            if let Some(aggregate_function) = aggregate_function {
                aggregate_function(target_base_line, base_line)?;
            }
            // aggregated_base_lines_mapping[grouping_key][1].append(base_line)
            aggregated_base_lines.push(base_line.clone());
        } else {
            // target_base_line = self._prepare_base_line_for_taxes_computation(
            //     new_base_line,
            //     **grouping_key,
            //     computation_key=computation_key,
            //     tax_details={**base_line['tax_details'], 'taxes_data': [dict(tax_data) for tax_data in ...]},
            // )
            let tax_details = {
                let tax_details = util::req(bl, "tax_details")?;
                let mut tax_details = util::as_obj(&tax_details)?.clone();
                let taxes_data = util::req_list(&tax_details, "taxes_data")?;
                tax_details.insert("taxes_data".to_string(), Value::from_vec(taxes_data));
                Value::Object(tax_details)
            };
            let mut kwargs = util::as_obj(&grouping_key)?.clone();
            kwargs.insert("computation_key".to_string(), computation_key.clone());
            kwargs.insert("tax_details".to_string(), tax_details);
            let target_base_line = util::call_value(
                recs,
                "_prepare_base_line_for_taxes_computation",
                &[new_base_line],
                &kwargs,
            )
            .await?;
            aggregated_base_lines_mapping.push((key, (target_base_line, vec![base_line.clone()])));
            // order_base_lines_mapping.append(('group', grouping_key))
            order_base_lines_mapping.push(("group", grouping_key));
            if let Some(aggregate_function) = aggregate_function {
                let (target_base_line, _) = &mut aggregated_base_lines_mapping.last_mut().expect("just pushed").1;
                aggregate_function(target_base_line, base_line)?;
            }
        }
    }

    let mut new_base_lines: Vec<Value> = Vec::new();
    for (quid, item) in &order_base_lines_mapping {
        if *quid == "line_without_group" {
            new_base_lines.push(item.clone());
            continue;
        }
        let key = util::map_key(item);
        let position = aggregated_base_lines_mapping
            .iter()
            .position(|(k, _)| *k == key)
            .ok_or_else(|| OdooError::internal("grouping key missing from the aggregated mapping"))?;
        let (target_base_line, aggregated_base_lines) = &aggregated_base_lines_mapping[position].1;
        let mut target_base_line = target_base_line.clone();
        let aggregated_base_lines = aggregated_base_lines.clone();

        // Remove zero lines.
        // if target_base_line['currency_id'].is_zero(target_base_line['price_unit']): continue
        let currency = util::req(util::as_obj(&target_base_line)?, "currency_id")?;
        let price_unit = util::req_float(util::as_obj(&target_base_line)?, "price_unit")?;
        if util::currency_is_zero(recs, &currency, price_unit).await? {
            continue;
        }

        // Compute the analytic distribution for the new base line.
        // To do so, we have to aggregate the analytic distribution of each line that has been aggregated.
        // We need to take care about the negative lines but also of the negative distribution.
        // Suppose:
        // - line1 of 1000 having an analytic distribution of 100%
        // - line2 of -100 having an analytic distribution of 50%
        // After the aggregation, the result will be an analytic distribution of
        // ((1000 * 1) + (-100 * 0.5)) / (1000 - 100) = 1.055555556
        // In the special case the aggregated line total is 0, set analytic distribution to 100% by default
        // (could be anything since 100% of 0 or 50% of 0 is the same)
        let mut total_factor = 0.0;
        // analytic_distribution_to_aggregate = defaultdict(float), keyed by the account id
        let mut analytic_distribution_to_aggregate: Vec<(String, f64)> = Vec::new();
        for aggregated_base_line in &aggregated_base_lines {
            let abl = util::as_obj(aggregated_base_line)?;
            let amount = util::req_float(
                util::as_obj(&util::req(abl, "tax_details")?)?,
                "raw_total_excluded_currency",
            )?;
            total_factor += amount;
            // for account_id, distribution in (aggregated_base_line['analytic_distribution'] or {}).items()
            if let Some(distribution) = util::opt(abl, "analytic_distribution").filter(|d| d.is_truthy()) {
                for (account_id, percentage) in util::as_obj(&distribution)? {
                    let percentage = percentage.to_f64().ok_or_else(|| {
                        OdooError::internal(format!("expected a float distribution, got {percentage}"))
                    })?;
                    upsert_f64(
                        &mut analytic_distribution_to_aggregate,
                        account_id.clone(),
                        percentage * amount / 100.0,
                    );
                }
            }
        }
        let mut analytic_distribution = Object::new();
        for (account_id, amount) in analytic_distribution_to_aggregate {
            // analytic_distribution[account_id] = (amount * 100 / total_factor) if total_factor else 100.0
            let percentage = if total_factor != 0.0 { amount * 100.0 / total_factor } else { 100.0 };
            analytic_distribution.insert(account_id, Value::from(percentage));
        }
        util::set_field(&mut target_base_line, "analytic_distribution", Value::Object(analytic_distribution))?;

        new_base_lines.push(target_base_line);
    }

    Ok(new_base_lines)
}

/// `defaultdict(float)[k] += v` on an insertion-ordered list of pairs.
fn upsert_f64(map: &mut Vec<(String, f64)>, key: String, delta: f64) {
    match map.iter_mut().find(|(k, _)| *k == key) {
        Some((_, value)) => *value += delta,
        None => map.push((key, delta)),
    }
}

// ---------------------------------------------------------------------------
// `_reduce_base_lines_to_target_amount` (account_tax.py:3576-3806)
// ---------------------------------------------------------------------------

method! {
    /// `_reduce_base_lines_to_target_amount(base_lines, company, amount_type, amount, computation_key=None, grouping_function=None, aggregate_function=None, document_tax_mode=None)`:
    ///
    /// :param base_lines:          A list of base lines generated using the '_prepare_base_line_for_taxes_computation' method.
    /// :param company:             The company of the base lines.
    /// :param amount_type:         'fixed' or 'percent' indicating the type of the down payment.
    /// :param amount:              The amount of the down payment in case of 'fixed' amount_type. Otherwise, a percentage [0-100].
    /// :param computation_key:     The key that will be used to split the base lines to round the tax amounts.
    /// :param grouping_function:   An optional function taking a base line as parameter and returning a grouping key
    ///                             being the way the base lines will be aggregated all together.
    ///                             By default, the base lines will be aggregated by taxes.
    /// :param aggregate_function:  An optional function taking the 2 base lines as parameter to be aggregated together.
    /// :param document_tax_mode:   The tax mode of the document.
    /// :return:                    A new list of base lines having total amounts exactly matching the expected 'amount'/'amount_type'.
    ///     (account_tax.py:3576)
    pub(crate) async fn _reduce_base_lines_to_target_amount(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let base_lines: Value = util::required(&mut p, "base_lines")?;
        let company: Value = util::required(&mut p, "company")?;
        let amount_type: String = util::required(&mut p, "amount_type")?;
        let amount: f64 = util::required(&mut p, "amount")?;
        let computation_key: Value = p.get("computation_key", Value::Null)?;
        let grouping_function: Value = p.get("grouping_function", Value::Bool(false))?;
        let aggregate_function: Value = p.get("aggregate_function", Value::Bool(false))?;
        let _document_tax_mode: Value = p.get("document_tax_mode", Value::Null)?;
        p.done()?;
        // The two functions are Python callables: they cannot travel through
        // the dynamic-call convention, only `None` is accepted here.
        if grouping_function.is_truthy() || aggregate_function.is_truthy() {
            todo!(
                "TODO(port): account_tax.py:3577 the callable grouping_function/aggregate_function \
                 cannot travel through the dynamic-call convention (needs a callable convention \
                 with the caller units)"
            );
        }
        Ok(Value::from_vec(
            reduce_base_lines_to_target_amount(
                recs,
                &util::value_list(&base_lines)?,
                &company,
                &amount_type,
                amount,
                &computation_key,
                None,
                None,
            )
            .await?,
        )
        .into())
    }
}

/// The body of `_reduce_base_lines_to_target_amount`: returns the new base
/// lines. The optional Python callables are synchronous and operate on the
/// dict data; they cannot travel through the dynamic-call convention, so the
/// registered method only accepts `None` (see the `todo!` seam).
pub(crate) async fn reduce_base_lines_to_target_amount(
    recs: &Records,
    base_lines: &[Value],
    company: &Value,
    amount_type: &str,
    amount: f64,
    computation_key: &Value,
    grouping_function: Option<util::UserGrouping<'_>>,
    aggregate_function: Option<util::UserAggregate<'_>>,
) -> OdooResult<Vec<Value>> {
    if base_lines.is_empty() {
        return Ok(Vec::new());
    }
    let first = util::as_obj(&base_lines[0])?;
    let currency = util::req(first, "currency_id")?;
    let rate = util::req_float(first, "rate")?;
    let company_currency = util::company_currency(recs, company).await?;

    // Compute the current total amount of the base lines.
    // def grouping_function_total(base_line, tax_data): return True (account_tax.py:3609)
    let values_per_grouping_key =
        util::aggregate_values_per_grouping_key(recs, base_lines, util::AggregateGrouping::Total).await?;
    let mut total_amount_currency = 0.0;
    let mut total_amount = 0.0;
    for (_, values) in &values_per_grouping_key {
        total_amount_currency +=
            util::req_float(values, "total_excluded_currency")? + util::req_float(values, "tax_amount_currency")?;
        total_amount += util::req_float(values, "total_excluded")? + util::req_float(values, "tax_amount")?;
    }

    // Compute the current total tax amount per tax.
    // def grouping_function_tax(base_line, tax_data): return str(tax_data['tax'].id) if tax_data else None
    //     (account_tax.py:3624)
    let values_per_grouping_key =
        util::aggregate_values_per_grouping_key(recs, base_lines, util::AggregateGrouping::TaxIdStr).await?;
    let mut tax_amounts_per_tax: Vec<(String, Object)> = Vec::new();
    for (grouping_key, values) in &values_per_grouping_key {
        // `if grouping_key` — the tax-less lines are grouped under None
        if !grouping_key.is_truthy() {
            continue;
        }
        let tax_id_str = grouping_key
            .as_str()
            .ok_or_else(|| OdooError::internal(format!("expected a str tax id, got {grouping_key}")))?
            .to_string();
        tax_amounts_per_tax.push((
            tax_id_str,
            vals! {
                "tax_amount_currency": Value::from(util::req_float(values, "tax_amount_currency")?),
                "tax_amount": Value::from(util::req_float(values, "tax_amount")?),
                "base_amount_currency": Value::from(util::req_float(values, "base_amount_currency")?),
                "base_amount": Value::from(util::req_float(values, "base_amount")?),
            },
        ));
    }

    // Turn the 'amount_type' / 'amount' into a percentage and the total amounts to be reached
    // from the base lines.
    let sign: f64 = if amount < 0.0 { -1.0 } else { 1.0 };
    let signed_amount = sign * amount;
    let (percentage, expected_total_amount_currency, expected_total_amount) = if amount_type == "fixed" {
        // percentage = (signed_amount / total_amount_currency) if total_amount_currency else 0.0
        let percentage = if total_amount_currency != 0.0 { signed_amount / total_amount_currency } else { 0.0 };
        // expected_total_amount_currency = currency.round(amount)
        let expected_total_amount_currency = util::currency_round(recs, &currency, amount).await?;
        // expected_total_amount = company.currency_id.round(expected_total_amount_currency / rate) if rate else 0.0
        let expected_total_amount = if rate != 0.0 {
            util::currency_round(recs, &company_currency, expected_total_amount_currency / rate).await?
        } else {
            0.0
        };
        (percentage, expected_total_amount_currency, expected_total_amount)
    } else {
        // if amount_type == 'percent':
        let percentage = signed_amount / 100.0;
        let expected_total_amount_currency =
            util::currency_round(recs, &currency, total_amount_currency * sign * percentage).await?;
        let expected_total_amount =
            util::currency_round(recs, &company_currency, total_amount * sign * percentage).await?;
        (percentage, expected_total_amount_currency, expected_total_amount)
    };

    // Compute the expected amounts.
    let mut expected_tax_amounts: Vec<(String, Object)> = Vec::new();
    for (tax_id_str, tax_amounts) in &tax_amounts_per_tax {
        expected_tax_amounts.push((
            tax_id_str.clone(),
            vals! {
                "tax_amount_currency": Value::from(util::currency_round(
                    recs,
                    &currency,
                    util::req_float(tax_amounts, "tax_amount_currency")? * sign * percentage,
                )
                .await?),
                "tax_amount": Value::from(util::currency_round(
                    recs,
                    &company_currency,
                    util::req_float(tax_amounts, "tax_amount")? * sign * percentage,
                )
                .await?),
                "base_amount_currency": Value::from(util::currency_round(
                    recs,
                    &currency,
                    util::req_float(tax_amounts, "base_amount_currency")? * sign * percentage,
                )
                .await?),
                "base_amount": Value::from(util::currency_round(
                    recs,
                    &company_currency,
                    util::req_float(tax_amounts, "base_amount")? * sign * percentage,
                )
                .await?),
            },
        ));
    }
    let expected_base_amount_currency = expected_total_amount_currency
        - expected_tax_amounts
            .iter()
            .map(|(_, values)| util::req_float(values, "tax_amount_currency"))
            .sum::<OdooResult<f64>>()?;
    let expected_base_amount = expected_total_amount
        - expected_tax_amounts
            .iter()
            .map(|(_, values)| util::req_float(values, "tax_amount"))
            .sum::<OdooResult<f64>>()?;

    // Reduce the base lines to minimize the number of lines.
    let reduced_base_lines = reduce_base_lines_with_grouping_function(
        recs,
        base_lines,
        grouping_function,
        aggregate_function,
        None,
        computation_key,
    )
    .await?;
    if reduced_base_lines.is_empty() {
        return Ok(Vec::new());
    }

    // Reduce the unit price to approach the target amount.
    let mut new_base_lines: Vec<Value> = Vec::new();
    for base_line in &reduced_base_lines {
        // self._prepare_base_line_for_taxes_computation(
        //     base_line,
        //     price_unit=base_line['price_unit'] * sign * percentage,
        //     computation_key=computation_key,
        // )
        let price_unit = util::req_float(util::as_obj(base_line)?, "price_unit")?;
        let kwargs = vals! {
            "price_unit": Value::from(price_unit * sign * percentage),
            "computation_key": computation_key.clone(),
        };
        let new_base_line = util::call_value(
            recs,
            "_prepare_base_line_for_taxes_computation",
            &[base_line.clone()],
            &kwargs,
        )
        .await?;
        new_base_lines.push(new_base_line);
    }
    // self._add_tax_details_in_base_lines(new_base_lines, company) — the Python
    // mutates the dicts; the port's mutators return the updated list (the
    // mutator convention, see the module documentation of `account_tax_4`).
    let expected_len = new_base_lines.len();
    let returned = util::call_value(
        recs,
        "_add_tax_details_in_base_lines",
        &[Value::from_vec(new_base_lines), company.clone()],
        &Object::new(),
    )
    .await?;
    let new_base_lines = util::mutator_list(&returned, expected_len, "_add_tax_details_in_base_lines")?;
    let returned = util::call_value(
        recs,
        "_round_base_lines_tax_details",
        &[Value::from_vec(new_base_lines), company.clone()],
        &Object::new(),
    )
    .await?;
    let mut new_base_lines = util::mutator_list(&returned, expected_len, "_round_base_lines_tax_details")?;

    // Smooth distribution of the delta tax/base amounts.
    // sorted_base_lines = sorted(new_base_lines, key=lambda base_line:
    //     (bool(base_line['special_type']), -base_line['tax_details']['total_excluded_currency']))
    // — Python's `sorted` is stable; the port sorts the positions into
    // `new_base_lines`, so the mutations below affect the same dicts.
    let sort_keys: Vec<(bool, f64)> = new_base_lines
        .iter()
        .map(|base_line| {
            let bl = util::as_obj(base_line)?;
            let special_type = util::req(bl, "special_type")?.is_truthy();
            let total_excluded_currency = util::req_float(
                util::as_obj(&util::req(bl, "tax_details")?)?,
                "total_excluded_currency",
            )?;
            Ok((special_type, -total_excluded_currency))
        })
        .collect::<OdooResult<Vec<_>>>()?;
    let mut sorted_positions: Vec<usize> = (0..new_base_lines.len()).collect();
    sorted_positions.sort_by(|&a, &b| {
        sort_keys[a]
            .partial_cmp(&sort_keys[b])
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let values_per_grouping_key =
        util::aggregate_values_per_grouping_key(recs, &new_base_lines, util::AggregateGrouping::TaxIdStr).await?;
    let mut current_tax_amounts_per_tax: Vec<(String, Object)> = Vec::new();
    for (grouping_key, values) in &values_per_grouping_key {
        if !grouping_key.is_truthy() {
            continue;
        }
        let tax_id_str = grouping_key
            .as_str()
            .ok_or_else(|| OdooError::internal(format!("expected a str tax id, got {grouping_key}")))?
            .to_string();
        current_tax_amounts_per_tax.push((
            tax_id_str,
            vals! {
                "tax_amount_currency": Value::from(util::req_float(values, "tax_amount_currency")?),
                "tax_amount": Value::from(util::req_float(values, "tax_amount")?),
                "base_amount_currency": Value::from(util::req_float(values, "base_amount_currency")?),
                "base_amount": Value::from(util::req_float(values, "base_amount")?),
            },
        ));
    }
    for (tax_id_str, tax_amounts) in &current_tax_amounts_per_tax {
        // expected_tax_amounts[tax_id_str] — a missing key is a Python KeyError
        let expected = &expected_tax_amounts
            .iter()
            .find(|(key, _)| key == tax_id_str)
            .ok_or_else(|| OdooError::internal(format!("KeyError: {tax_id_str:?} in expected_tax_amounts")))?
            .1;
        for (delta_suffix, delta_tax_amount, delta_base_amount, delta_currency) in [
            (
                "_currency",
                util::req_float(expected, "tax_amount_currency")?
                    - util::req_float(tax_amounts, "tax_amount_currency")?,
                util::req_float(expected, "base_amount_currency")?
                    - util::req_float(tax_amounts, "base_amount_currency")?,
                currency.clone(),
            ),
            (
                "",
                util::req_float(expected, "tax_amount")? - util::req_float(tax_amounts, "tax_amount")?,
                util::req_float(expected, "base_amount")? - util::req_float(tax_amounts, "base_amount")?,
                company_currency.clone(),
            ),
        ] {
            let precision_digits = util::currency_decimal_places(recs, &delta_currency).await?;
            // Tax amount.
            // tax_amount_currency = tax_amounts['tax_amount_currency']
            let current_tax_amount_currency = util::req_float(tax_amounts, "tax_amount_currency")?;
            if current_tax_amount_currency != 0.0 {
                // target_factors = [{'factor': abs(tax_data['tax_amount_currency'] / tax_amount_currency),
                //                    'base_line': base_line, 'tax_data': tax_data} ...]
                // — the Python dicts alias the base lines and tax data; only
                // 'factor' is read by the distribution, so the port keeps the
                // (base line, tax data) positions and mutates them directly.
                let targets =
                    matching_tax_data(&new_base_lines, &sorted_positions, tax_id_str, "tax_amount_currency", current_tax_amount_currency)?;
                let target_factors: Vec<Value> = targets
                    .iter()
                    .map(|(_, _, factor)| v!({"factor": Value::from(*factor)}))
                    .collect();
                let amounts_to_distribute =
                    distribute_delta(recs, precision_digits, delta_tax_amount, &target_factors).await?;
                for (j, amount_to_distribute) in amounts_to_distribute.iter().enumerate() {
                    let Some(&(base_line_position, tax_data_position, _)) = targets.get(j) else {
                        break;
                    };
                    let amount = amount_to_distribute.to_f64().unwrap_or(0.0);
                    add_tax_data_field(
                        &mut new_base_lines[base_line_position],
                        tax_data_position,
                        &format!("tax_amount{delta_suffix}"),
                        amount,
                    )?;
                }
            }

            // Base amount.
            // base_amount_currency = tax_amounts['base_amount_currency']
            let current_base_amount_currency = util::req_float(tax_amounts, "base_amount_currency")?;
            if current_base_amount_currency != 0.0 {
                let targets = matching_tax_data(
                    &new_base_lines,
                    &sorted_positions,
                    tax_id_str,
                    "base_amount_currency",
                    current_base_amount_currency,
                )?;
                let target_factors: Vec<Value> = targets
                    .iter()
                    .map(|(_, _, factor)| v!({"factor": Value::from(*factor)}))
                    .collect();
                let amounts_to_distribute =
                    distribute_delta(recs, precision_digits, delta_base_amount, &target_factors).await?;
                for (j, amount_to_distribute) in amounts_to_distribute.iter().enumerate() {
                    let Some(&(base_line_position, tax_data_position, _)) = targets.get(j) else {
                        break;
                    };
                    let amount = amount_to_distribute.to_f64().unwrap_or(0.0);
                    add_tax_data_field(
                        &mut new_base_lines[base_line_position],
                        tax_data_position,
                        &format!("base_amount{delta_suffix}"),
                        amount,
                    )?;
                }
            }
        }
    }

    let values_per_grouping_key =
        util::aggregate_values_per_grouping_key(recs, &new_base_lines, util::AggregateGrouping::Total).await?;
    let mut current_base_amount_currency = 0.0;
    let mut current_base_amount = 0.0;
    for (_, values) in &values_per_grouping_key {
        current_base_amount_currency += util::req_float(values, "total_excluded_currency")?;
        current_base_amount += util::req_float(values, "total_excluded")?;
    }
    for (delta_suffix, delta_base_amount, delta_currency) in [
        ("_currency", expected_base_amount_currency - current_base_amount_currency, currency.clone()),
        ("", expected_base_amount - current_base_amount, company_currency.clone()),
    ] {
        let precision_digits = util::currency_decimal_places(recs, &delta_currency).await?;
        // target_factors = [{'factor': abs((total_excluded_currency + delta_total_excluded_currency)
        //                  / current_base_amount_currency) if current_base_amount_currency else 0.0,
        //                  'base_line': base_line} ...]
        let mut targets: Vec<(usize, f64)> = Vec::new();
        for &base_line_position in &sorted_positions {
            let bl = util::as_obj(&new_base_lines[base_line_position])?;
            let tax_details_value = util::req(bl, "tax_details")?;
            let tax_details = util::as_obj(&tax_details_value)?;
            let factor = if current_base_amount_currency != 0.0 {
                ((util::req_float(tax_details, "total_excluded_currency")?
                    + util::req_float(tax_details, "delta_total_excluded_currency")?)
                    / current_base_amount_currency)
                    .abs()
            } else {
                0.0
            };
            targets.push((base_line_position, factor));
        }
        let target_factors: Vec<Value> = targets
            .iter()
            .map(|(_, factor)| v!({"factor": Value::from(*factor)}))
            .collect();
        let amounts_to_distribute =
            distribute_delta(recs, precision_digits, delta_base_amount, &target_factors).await?;
        for (j, amount_to_distribute) in amounts_to_distribute.iter().enumerate() {
            let Some(&(base_line_position, _)) = targets.get(j) else {
                break;
            };
            let amount = amount_to_distribute.to_f64().unwrap_or(0.0);
            add_tax_details_field(
                &mut new_base_lines[base_line_position],
                &format!("delta_total_excluded{delta_suffix}"),
                amount,
            )?;
        }
    }

    for base_line in new_base_lines.iter_mut() {
        // base_line['price_unit'] += base_line['tax_details']['delta_total_excluded_currency']
        let delta = util::req_float(
            util::as_obj(&util::req(util::as_obj(base_line)?, "tax_details")?)?,
            "delta_total_excluded_currency",
        )?;
        util::add_field(base_line, "price_unit", delta)?;
    }

    Ok(new_base_lines)
}

/// The (base line position, tax data position, factor) triplets of every
/// `tax_data` whose `str(tax.id)` is `tax_id_str`, in the sorted base line
/// order (account_tax.py:3728-3737 / :3750-3759). The factor is
/// `abs(tax_data[amount_field] / divisor)`.
fn matching_tax_data(
    new_base_lines: &[Value],
    sorted_positions: &[usize],
    tax_id_str: &str,
    amount_field: &str,
    divisor: f64,
) -> OdooResult<Vec<(usize, usize, f64)>> {
    let mut targets: Vec<(usize, usize, f64)> = Vec::new();
    for &base_line_position in sorted_positions {
        let bl = util::as_obj(&new_base_lines[base_line_position])?;
        let taxes_data = util::req_list(util::as_obj(&util::req(bl, "tax_details")?)?, "taxes_data")?;
        for (tax_data_position, tax_data) in taxes_data.iter().enumerate() {
            let td = util::as_obj(tax_data)?;
            let tax = util::req(td, "tax")?;
            if util::str_of_id(&tax)? == tax_id_str {
                let factor = (util::req_float(td, amount_field)? / divisor).abs();
                targets.push((base_line_position, tax_data_position, factor));
            }
        }
    }
    Ok(targets)
}

/// `self._distribute_delta_amount_smoothly(precision_digits=..., delta_amount=..., target_factors=...)`
/// (account_tax.py:1873, unit account_tax_3), through the dynamic call.
async fn distribute_delta(
    recs: &Records,
    precision_digits: i64,
    delta_amount: f64,
    target_factors: &[Value],
) -> OdooResult<Vec<Value>> {
    util::value_list(
        &util::call_value(
            recs,
            "_distribute_delta_amount_smoothly",
            &[],
            &vals! {
                "precision_digits": Value::Int(precision_digits),
                "delta_amount": Value::from(delta_amount),
                "target_factors": Value::from_vec(target_factors.to_vec()),
            },
        )
        .await?,
    )
}

/// `tax_data[field] += amount` on the tax data of a base line.
fn add_tax_data_field(base_line: &mut Value, tax_data_position: usize, field: &str, amount: f64) -> OdooResult<()> {
    let bl = util::as_obj_mut(base_line)?;
    let tax_details = bl
        .get_mut("tax_details")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| OdooError::internal("base line has no 'tax_details' dict"))?;
    let taxes_data = tax_details
        .get_mut("taxes_data")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| OdooError::internal("tax details has no 'taxes_data' list"))?;
    let tax_data = taxes_data
        .get_mut(tax_data_position)
        .and_then(Value::as_object_mut)
        .ok_or_else(|| OdooError::internal("tax data position out of range"))?;
    let current = util::req_float(tax_data, field)?;
    tax_data.insert(field.to_string(), Value::from(current + amount));
    Ok(())
}

/// `tax_details[field] += amount` on a base line.
fn add_tax_details_field(base_line: &mut Value, field: &str, amount: f64) -> OdooResult<()> {
    let bl = util::as_obj_mut(base_line)?;
    let tax_details = bl
        .get_mut("tax_details")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| OdooError::internal("base line has no 'tax_details' dict"))?;
    let current = util::req_float(tax_details, field)?;
    tax_details.insert(field.to_string(), Value::from(current + amount));
    Ok(())
}

// ---------------------------------------------------------------------------
// `_partition_base_lines_taxes` (account_tax.py:3808-3837)
// ---------------------------------------------------------------------------

method! {
    /// `_partition_base_lines_taxes(base_lines, partition_function)`: partition
    /// the taxes of base lines passed as parameter.
    ///
    /// [!] Mirror of the same method in account_tax.js.
    /// PLZ KEEP BOTH METHODS CONSISTENT WITH EACH OTHERS.
    ///
    /// :param base_lines:              The base lines.
    /// :param partition_function:      A function taking <base_line, tax_data> as parameter and returning
    ///                                 True if the tax has to be kept or not.
    /// :return:                        A tuple <base_lines_partition_taxes, has_taxes_to_exclude> where
    ///     * base_lines_partition_taxes:   A list of tuple <base_line, taxes_to_keep, taxes_to_exclude>
    ///     * has_taxes_to_exclude:         A boolean indicating if at least one tax to exclude has been found.
    ///     (account_tax.py:3808)
    pub(crate) async fn _partition_base_lines_taxes(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let _ = recs;
        let mut p = Params::new(args, kwargs);
        let _base_lines: Value = util::required(&mut p, "base_lines")?;
        let _partition_function: Value = util::required(&mut p, "partition_function")?;
        p.done()?;
        // `partition_function` is a required Python callable: it cannot travel
        // through the dynamic-call convention at all. The ported callers (the
        // internal ones) use the impl of this module directly.
        todo!(
            "TODO(port): account_tax.py:3809 the required callable partition_function cannot travel \
             through the dynamic-call convention (the ported callers use the internal impl)"
        );
    }
}

/// The body of `_partition_base_lines_taxes`: returns the partition entries
/// and the `has_taxes_to_exclude` flag. The Python wraps the exclude rule in
/// `partition_function = lambda bl, td: not exclude_function(bl, td)`; the
/// port takes the exclude rule directly and inverts it here.
pub(crate) async fn partition_base_lines_taxes(
    recs: &Records,
    base_lines: &[Value],
    exclude: &util::Exclude<'_>,
) -> OdooResult<(Vec<Value>, bool)> {
    let mut has_taxes_to_exclude = false;
    let mut base_lines_partition_taxes: Vec<Value> = Vec::new();
    for base_line in base_lines {
        let bl = util::as_obj(base_line)?;
        let taxes_data = util::req_list(util::as_obj(&util::req(bl, "tax_details")?)?, "taxes_data")?;
        // taxes_to_keep / taxes_to_exclude: empty `account.tax` recordsets —
        // the port carries them as their ids; `+=` concatenates recordsets.
        let mut taxes_to_keep: Vec<i64> = Vec::new();
        let mut taxes_to_exclude: Vec<i64> = Vec::new();
        for tax_data in &taxes_data {
            let td = util::as_obj(tax_data)?;
            // if partition_function(base_line, tax_data): ... else: ...
            let tax = util::req(td, "tax")?;
            if !util::is_excluded(recs, exclude, base_line, tax_data).await? {
                taxes_to_keep.extend(util::ids_of_value(&tax)?);
            } else {
                taxes_to_exclude.extend(util::ids_of_value(&tax)?);
            }
        }
        // `if taxes_to_exclude:` — the recordset is non-empty
        if !taxes_to_exclude.is_empty() {
            has_taxes_to_exclude = true;
        }
        base_lines_partition_taxes.push(Value::Tuple(vec![
            base_line.clone(),
            Value::from_vec(taxes_to_keep.into_iter().map(Value::Int).collect::<Vec<_>>()),
            Value::from_vec(taxes_to_exclude.into_iter().map(Value::Int).collect::<Vec<_>>()),
        ]));
    }
    Ok((base_lines_partition_taxes, has_taxes_to_exclude))
}

// ---------------------------------------------------------------------------
// `_prepare_discountable_base_lines` (account_tax.py:3839-3857)
// ---------------------------------------------------------------------------

method! {
    /// `_prepare_discountable_base_lines(base_lines, company, exclude_function=None)`:
    /// prepare base lines on which we can compute all kind of discount.
    /// This method remove all part of base lines / taxes that are not eligible for a discount.
    /// Those taxes are given by the '_can_be_discounted' method giving False if not discountable.
    ///
    /// [!] Mirror of the same method in account_tax.js.
    /// PLZ KEEP BOTH METHODS CONSISTENT WITH EACH OTHERS.
    ///
    /// :param base_lines:          A list of base lines generated using the '_prepare_base_line_for_taxes_computation' method.
    /// :param company:             The company of the base lines.
    /// :param exclude_function:    An optional function taking a base line and a tax_data as parameter and returning
    ///                             a boolean indicating if the tax_data has to be exclude from the computation.
    /// :return:                    The base lines that are discountable.
    ///     (account_tax.py:3839)
    pub(crate) async fn _prepare_discountable_base_lines(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let base_lines: Value = util::required(&mut p, "base_lines")?;
        let company: Value = util::required(&mut p, "company")?;
        let exclude_function: Value = p.get("exclude_function", Value::Bool(false))?;
        p.done()?;
        // `exclude_function` is a Python callable: it cannot travel through
        // the dynamic-call convention, only `None` is accepted here.
        let exclude_function = if exclude_function.is_truthy() {
            todo!(
                "TODO(port): account_tax.py:3850 the callable exclude_function cannot travel through \
                 the dynamic-call convention (needs a callable convention with the caller units)"
            );
        } else {
            None
        };
        Ok(Value::from_vec(
            prepare_discountable_base_lines(recs, &util::value_list(&base_lines)?, &company, exclude_function).await?,
        )
        .into())
    }
}

/// The body of `_prepare_discountable_base_lines`:
/// `dispatch_exclude_function = lambda base_line, tax_data:
///  not tax_data['tax']._can_be_discounted() or (exclude_function and exclude_function(base_line, tax_data))`
/// then `_dispatch_taxes_into_new_base_lines(base_lines, company, dispatch_exclude_function)`.
pub(crate) async fn prepare_discountable_base_lines(
    recs: &Records,
    base_lines: &[Value],
    company: &Value,
    exclude_function: Option<util::UserPredicate2<'_>>,
) -> OdooResult<Vec<Value>> {
    super::dispatch::dispatch_taxes_into_new_base_lines_impl(
        recs,
        base_lines,
        company,
        &util::Exclude::NotDiscountable(exclude_function),
    )
    .await
}
