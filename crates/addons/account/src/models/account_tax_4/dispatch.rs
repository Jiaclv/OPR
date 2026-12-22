//! The lines dispatching of `odoo/addons/account/models/account_tax.py`
//! lines 3972-4375 (unit account-mdl-account_tax_4):
//! `_dispatch_taxes_into_new_base_lines`, `_turn_removed_taxes_into_new_base_lines`,
//! `_dispatch_global_discount_lines`, `_squash_global_discount_lines`,
//! `_dispatch_return_of_merchandise_lines` and `_squash_return_of_merchandise_lines`.

use std::collections::VecDeque;

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::method::Params;
use odoo_orm::prelude::*;

use super::helpers::{fix_one_base_line, merge_tax_details};
use super::split::{split_base_line, split_tax_data};
use super::util;

// ---------------------------------------------------------------------------
// `_dispatch_taxes_into_new_base_lines` (account_tax.py:3972-4141)
// ---------------------------------------------------------------------------

method! {
    /// `_dispatch_taxes_into_new_base_lines(base_lines, company, exclude_function)`:
    /// extract taxes from base lines and turn them into sub-base lines.
    ///
    /// [!] Mirror of the same method in account_tax.js.
    /// PLZ KEEP BOTH METHODS CONSISTENT WITH EACH OTHERS.
    ///
    /// :param base_lines:          A list of base lines generated using the '_prepare_base_line_for_taxes_computation' method.
    /// :param company:             The company owning the base lines.
    /// :param exclude_function:    A function taking a base line and a tax_data as parameter and returning
    ///                             a boolean indicating if the tax_data has to be exclude or not.
    /// :return:                    The new base lines with some extra data that have been removed.
    ///                             The newly created base lines will be under the 'removed_taxes_data_base_lines' key.
    ///     (account_tax.py:3972)
    pub(crate) async fn _dispatch_taxes_into_new_base_lines(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let _ = recs;
        let mut p = Params::new(args, kwargs);
        let _base_lines: Value = util::required(&mut p, "base_lines")?;
        let _company: Value = util::required(&mut p, "company")?;
        let _exclude_function: Value = util::required(&mut p, "exclude_function")?;
        p.done()?;
        // `exclude_function` is a required Python callable: it cannot travel
        // through the dynamic-call convention at all. The ported callers (the
        // internal ones) use the impl of this module directly.
        todo!(
            "TODO(port): account_tax.py:3973 the required callable exclude_function cannot travel \
             through the dynamic-call convention (the ported callers use the internal impl)"
        );
    }
}

/// The body of `_dispatch_taxes_into_new_base_lines`: returns the new base
/// lines, the removed ones under the `removed_taxes_data_base_lines` key.
pub(crate) async fn dispatch_taxes_into_new_base_lines_impl(
    recs: &Records,
    base_lines: &[Value],
    company: &Value,
    exclude: &util::Exclude<'_>,
) -> OdooResult<Vec<Value>> {
    // partition_function = lambda base_line, tax_data: not exclude_function(base_line, tax_data)
    // base_lines_partition_taxes = self._partition_base_lines_taxes(base_lines, partition_function)[0]
    let (base_lines_partition_taxes, _has_taxes_to_exclude) =
        super::reduce::partition_base_lines_taxes(recs, base_lines, exclude).await?;

    let mut new_base_lines_list: Vec<Vec<Value>> = vec![Vec::new(); base_lines.len()];
    let mut to_process: VecDeque<(usize, Value, Value)> = VecDeque::new();
    for (index, entry) in base_lines_partition_taxes.iter().enumerate() {
        // (base_line, taxes_to_keep, taxes_to_exclude)
        let taxes_to_exclude = util::value_list(entry)?
            .into_iter()
            .nth(2)
            .ok_or_else(|| OdooError::internal("expected a (base_line, taxes_to_keep, taxes_to_exclude) tuple"))?;
        to_process.push_back((index, base_lines[index].clone(), taxes_to_exclude));
    }

    while let Some((index, base_line, taxes_to_exclude)) = to_process.pop_front() {
        let bl = util::as_obj(&base_line)?;
        let tax_details = util::req(bl, "tax_details")?;
        let taxes_data = util::req_list(util::as_obj(&tax_details)?, "taxes_data")?;

        // Get the index of the next 'tax_data' to exclude.
        let exclusion_ids = util::ids_of_value(&taxes_to_exclude)?;
        let mut next_split_index: Option<usize> = None;
        for (i, tax_data) in taxes_data.iter().enumerate() {
            let td = util::as_obj(tax_data)?;
            let tax = util::req(td, "tax")?;
            if util::ids_contains(&exclusion_ids, &tax)? {
                next_split_index = Some(i);
                break;
            }
        }

        let Some(next_split_index) = next_split_index else {
            // new_base_lines_list[index].append(dict(base_line))
            new_base_lines_list[index].push(base_line.clone());
            continue;
        };

        let common_taxes_data: Vec<Value> = taxes_data[..next_split_index].to_vec();
        let tax_data_to_remove = taxes_data[next_split_index].clone();
        let remaining_taxes_data: Vec<Value> = taxes_data[next_split_index + 1..].to_vec();
        let remove = util::as_obj(&tax_data_to_remove)?;

        // Split 'tax_details'.
        let td = util::as_obj(&tax_details)?;
        let mut first_tax_details = Object::new();
        for key in [
            "raw_total_excluded_currency",
            "raw_total_excluded",
            "total_excluded_currency",
            "total_excluded",
            "delta_total_excluded_currency",
            "delta_total_excluded",
        ] {
            first_tax_details.insert(key.to_string(), util::req(td, key)?);
        }
        // first_tax_details['taxes_data'] = common_taxes_data
        first_tax_details.insert("taxes_data".to_string(), Value::from_vec(common_taxes_data.clone()));
        // first_tax_details['raw_total_included_currency'] = (
        //     first_tax_details['raw_total_excluded_currency']
        //     + sum(common_tax_data['raw_tax_amount_currency'] for common_tax_data in common_taxes_data))
        let common_raw_tax_amount_currency = common_taxes_data
            .iter()
            .map(|tax_data| util::req_float(util::as_obj(tax_data)?, "raw_tax_amount_currency"))
            .sum::<OdooResult<f64>>()?;
        first_tax_details.insert(
            "raw_total_included_currency".to_string(),
            Value::from(
                util::req_float(&first_tax_details, "raw_total_excluded_currency")? + common_raw_tax_amount_currency,
            ),
        );
        // first_tax_details['total_included_currency'] = (
        //     first_tax_details['total_excluded_currency']
        //     + first_tax_details['delta_total_excluded_currency']
        //     + sum(common_tax_data['tax_amount_currency'] for common_tax_data in common_taxes_data))
        let common_tax_amount_currency = common_taxes_data
            .iter()
            .map(|tax_data| util::req_float(util::as_obj(tax_data)?, "tax_amount_currency"))
            .sum::<OdooResult<f64>>()?;
        first_tax_details.insert(
            "total_included_currency".to_string(),
            Value::from(
                util::req_float(&first_tax_details, "total_excluded_currency")?
                    + util::req_float(&first_tax_details, "delta_total_excluded_currency")?
                    + common_tax_amount_currency,
            ),
        );
        // first_tax_details['raw_total_included'] = (
        //     first_tax_details['raw_total_excluded']
        //     + sum(common_tax_data['raw_tax_amount'] for common_tax_data in common_taxes_data))
        let common_raw_tax_amount = common_taxes_data
            .iter()
            .map(|tax_data| util::req_float(util::as_obj(tax_data)?, "raw_tax_amount"))
            .sum::<OdooResult<f64>>()?;
        first_tax_details.insert(
            "raw_total_included".to_string(),
            Value::from(util::req_float(&first_tax_details, "raw_total_excluded")? + common_raw_tax_amount),
        );
        // first_tax_details['total_included'] = (
        //     first_tax_details['total_excluded']
        //     + first_tax_details['delta_total_excluded']
        //     + sum(common_tax_data['tax_amount'] for common_tax_data in common_taxes_data))
        let common_tax_amount = common_taxes_data
            .iter()
            .map(|tax_data| util::req_float(util::as_obj(tax_data)?, "tax_amount"))
            .sum::<OdooResult<f64>>()?;
        first_tax_details.insert(
            "total_included".to_string(),
            Value::from(
                util::req_float(&first_tax_details, "total_excluded")?
                    + util::req_float(&first_tax_details, "delta_total_excluded")?
                    + common_tax_amount,
            ),
        );
        let mut second_tax_details = vals! {
            "raw_total_excluded_currency": Value::from(util::req_float(remove, "raw_tax_amount_currency")?),
            "raw_total_excluded": Value::from(util::req_float(remove, "raw_tax_amount")?),
            "total_excluded_currency": Value::from(util::req_float(remove, "tax_amount_currency")?),
            "total_excluded": Value::from(util::req_float(remove, "tax_amount")?),
            "delta_total_excluded_currency": Value::from(0.0),
            "delta_total_excluded": Value::from(0.0),
            "raw_total_included_currency": Value::from(util::req_float(remove, "raw_tax_amount_currency")?),
            "raw_total_included": Value::from(util::req_float(remove, "raw_tax_amount")?),
            "total_included_currency": Value::from(util::req_float(remove, "tax_amount_currency")?),
            "total_included": Value::from(util::req_float(remove, "tax_amount")?),
            "taxes_data": v!([]),
        };

        // target_factors = [{'factor': first_tax_details['raw_total_excluded_currency'], 'tax_details': ...},
        //                   {'factor': second_tax_details['raw_total_excluded_currency'], 'tax_details': ...}]
        // — the Python dicts alias the tax details; only 'factor' is read by
        // _split_tax_data, so the port passes the factors alone.
        let target_factors = Value::from_vec(vec![
            vals! {"factor": util::req(&first_tax_details, "raw_total_excluded_currency")?},
            vals! {"factor": util::req(&second_tax_details, "raw_total_excluded_currency")?},
        ]);

        for remaining_tax_data in remaining_taxes_data {
            let remaining = util::as_obj(&remaining_tax_data)?;
            let first_tax_data: Value;
            // if remaining_tax_data['tax'] in tax_data_to_remove['taxes']:
            let taxes_of_remove = util::ids_of_value(&util::req(remove, "taxes")?)?;
            let tax_of_remaining = util::req(remaining, "tax")?;
            if util::ids_contains(&taxes_of_remove, &tax_of_remaining)? {
                let new_remaining_taxes_data = split_tax_data(
                    recs,
                    &base_line,
                    &remaining_tax_data,
                    company,
                    &target_factors,
                )
                .await?;
                first_tax_data = new_remaining_taxes_data
                    .first()
                    .cloned()
                    .ok_or_else(|| OdooError::internal("split_tax_data returned no first tax data"))?;
                let second_tax_data = new_remaining_taxes_data
                    .get(1)
                    .cloned()
                    .ok_or_else(|| OdooError::internal("split_tax_data returned no second tax data"))?;
                // second_tax_details['taxes_data'].append(new_remaining_taxes_data[1])
                append_taxes_data(&mut second_tax_details, &second_tax_data)?;
                // second_tax_details['raw_total_included_currency'] += new_remaining_taxes_data[1]['raw_tax_amount_currency']
                let second = util::as_obj(&second_tax_data)?;
                util::add_obj_field(
                    &mut second_tax_details,
                    "raw_total_included_currency",
                    util::req_float(second, "raw_tax_amount_currency")?,
                )?;
                // second_tax_details['raw_total_included'] += new_remaining_taxes_data[1]['raw_tax_amount']
                util::add_obj_field(&mut second_tax_details, "raw_total_included", util::req_float(second, "raw_tax_amount")?)?;
                // second_tax_details['total_included_currency'] += new_remaining_taxes_data[1]['tax_amount_currency']
                util::add_obj_field(
                    &mut second_tax_details,
                    "total_included_currency",
                    util::req_float(second, "tax_amount_currency")?,
                )?;
                // second_tax_details['total_included'] += new_remaining_taxes_data[1]['tax_amount']
                util::add_obj_field(&mut second_tax_details, "total_included", util::req_float(second, "tax_amount")?)?;
            } else {
                first_tax_data = remaining_tax_data.clone();
            }

            // first_tax_details['taxes_data'].append(first_tax_data)
            append_taxes_data(&mut first_tax_details, &first_tax_data)?;
            let first = util::as_obj(&first_tax_data)?;
            // first_tax_details['raw_total_included_currency'] += first_tax_data['raw_tax_amount_currency']
            util::add_obj_field(
                &mut first_tax_details,
                "raw_total_included_currency",
                util::req_float(first, "raw_tax_amount_currency")?,
            )?;
            // first_tax_details['raw_total_included'] += first_tax_data['raw_tax_amount']
            util::add_obj_field(&mut first_tax_details, "raw_total_included", util::req_float(first, "raw_tax_amount")?)?;
            // first_tax_details['total_included_currency'] += first_tax_data['tax_amount_currency']
            util::add_obj_field(
                &mut first_tax_details,
                "total_included_currency",
                util::req_float(first, "tax_amount_currency")?,
            )?;
            // first_tax_details['total_included'] += first_tax_data['tax_amount']
            util::add_obj_field(&mut first_tax_details, "total_included", util::req_float(first, "tax_amount")?)?;
        }

        // Split 'base_line'.
        // The price-included part of the removed taxes has to be removed from the price of the first base line.
        let mut first_price_unit = util::req_float(bl, "price_unit")?;
        let mut removed_included_amount = 0.0;
        // removed_included_amount = sum(
        //     tax_data['raw_tax_amount_currency']
        //     for tax_data in [tax_data_to_remove] + second_tax_details['taxes_data']
        //     if tax_data['price_include'])
        {
            let td = util::as_obj(&tax_data_to_remove)?;
            if util::req(td, "price_include")?.is_truthy() {
                removed_included_amount += util::req_float(td, "raw_tax_amount_currency")?;
            }
            for tax_data in util::req_list(&second_tax_details, "taxes_data")? {
                let td = util::as_obj(&tax_data)?;
                if util::req(td, "price_include")?.is_truthy() {
                    removed_included_amount += util::req_float(td, "raw_tax_amount_currency")?;
                }
            }
        }
        // quantity_after_discount = base_line['quantity'] * (1 - base_line['discount'] / 100.0)
        let quantity_after_discount =
            util::req_float(bl, "quantity")? * (1.0 - util::req_float(bl, "discount")? / 100.0);
        // if removed_included_amount and quantity_after_discount:
        if removed_included_amount != 0.0 && quantity_after_discount != 0.0 {
            first_price_unit -= removed_included_amount / quantity_after_discount;
        }

        // first_taxes = self.env['account.tax']; for tax_data in first_tax_details['taxes_data']: first_taxes += tax_data['tax']
        let first_taxes = taxes_of(&first_tax_details)?;
        // first_base_line = self._prepare_base_line_for_taxes_computation(
        //     base_line, tax_ids=first_taxes, price_unit=first_price_unit, tax_details=first_tax_details)
        let first_kwargs = vals! {
            "tax_ids": first_taxes,
            "price_unit": Value::from(first_price_unit),
            "tax_details": Value::Object(first_tax_details.clone()),
        };
        let first_base_line = util::call_value(
            recs,
            "_prepare_base_line_for_taxes_computation",
            &[base_line.clone()],
            &first_kwargs,
        )
        .await?;

        // second_taxes = self.env['account.tax']; for tax_data in second_tax_details['taxes_data']: second_taxes += tax_data['tax']
        let second_taxes = taxes_of(&second_tax_details)?;
        // second_price_unit = (
        //     second_tax_details['raw_total_excluded_currency']
        //     + sum(sub_tax_data['raw_tax_amount_currency']
        //           for sub_tax_data in second_tax_details['taxes_data']
        //           if sub_tax_data['tax']._is_price_included(base_line['document_tax_mode']))
        // ) / (base_line['quantity'] or 1.0)
        let document_tax_mode = util::req(bl, "document_tax_mode")?;
        let mut second_price_unit_sum = util::req_float(&second_tax_details, "raw_total_excluded_currency")?;
        for sub_tax_data in util::req_list(&second_tax_details, "taxes_data")? {
            let sub = util::as_obj(&sub_tax_data)?;
            let tax = util::req(sub, "tax")?;
            let tax_recs = util::recs_of_value(recs, "account.tax", &tax)?;
            if util::call_bool(&tax_recs, "_is_price_included", &[document_tax_mode.clone()], &Object::new()).await? {
                second_price_unit_sum += util::req_float(sub, "raw_tax_amount_currency")?;
            }
        }
        let quantity = util::req_float(bl, "quantity")?;
        let second_price_unit = second_price_unit_sum / if quantity != 0.0 { quantity } else { 1.0 };
        // second_base_line = self._prepare_base_line_for_taxes_computation(
        //     base_line, tax_ids=second_taxes, price_unit=second_price_unit, discount=0.0,
        //     tax_details=second_tax_details, _removed_tax_data=tax_data_to_remove)
        let second_kwargs = vals! {
            "tax_ids": second_taxes,
            "price_unit": Value::from(second_price_unit),
            "discount": Value::from(0.0),
            "tax_details": Value::Object(second_tax_details.clone()),
            "_removed_tax_data": tax_data_to_remove.clone(),
        };
        let second_base_line = util::call_value(
            recs,
            "_prepare_base_line_for_taxes_computation",
            &[base_line.clone()],
            &second_kwargs,
        )
        .await?;

        // to_process = [(index, first_base_line, taxes_to_exclude),
        //               (index, second_base_line, taxes_to_exclude)] + to_process
        to_process.push_front((index, second_base_line, taxes_to_exclude.clone()));
        to_process.push_front((index, first_base_line, taxes_to_exclude));
    }

    // final_base_lines = []
    // for new_base_lines in new_base_lines_list:
    //     new_base_lines[0]['removed_taxes_data_base_lines'] = new_base_lines[1:]
    //     final_base_lines.append(new_base_lines[0])
    let mut final_base_lines = Vec::with_capacity(new_base_lines_list.len());
    for new_base_lines in new_base_lines_list {
        let mut entries = new_base_lines.into_iter();
        let mut first = entries
            .next()
            .ok_or_else(|| OdooError::internal("list index out of range (new_base_lines[0])"))?;
        util::set_field(&mut first, "removed_taxes_data_base_lines", Value::from_vec(entries.collect::<Vec<Value>>()))?;
        final_base_lines.push(first);
    }
    Ok(final_base_lines)
}

/// `taxes_data.append(tax_data)` on a tax details dict.
fn append_taxes_data(tax_details: &mut Object, tax_data: &Value) -> OdooResult<()> {
    let mut taxes_data = util::req_list(tax_details, "taxes_data")?;
    taxes_data.push(tax_data.clone());
    tax_details.insert("taxes_data".to_string(), Value::from_vec(taxes_data));
    Ok(())
}

/// The `tax_ids` recordset built by `first_taxes += tax_data['tax']` — a
/// concatenation of the tax ids, carried as a list-of-ids `Value`.
fn taxes_of(tax_details: &Object) -> OdooResult<Value> {
    let mut taxes: Vec<Value> = Vec::new();
    for tax_data in util::req_list(tax_details, "taxes_data")? {
        let td = util::as_obj(&tax_data)?;
        let tax = util::req(td, "tax")?;
        taxes.extend(util::ids_of_value(&tax)?.into_iter().map(Value::Int));
    }
    Ok(Value::from_vec(taxes))
}

// ---------------------------------------------------------------------------
// `_turn_removed_taxes_into_new_base_lines` (account_tax.py:4143-4164)
// ---------------------------------------------------------------------------

method! {
    /// `_turn_removed_taxes_into_new_base_lines(base_lines, company, grouping_function=None, aggregate_function=None)`:
    /// merge the sub 'removed_taxes_data_base_lines' generated by
    /// '_dispatch_taxes_into_new_base_lines' into the parent line.
    ///
    /// [!] Only added python-side.
    ///
    /// :param base_lines:          A list of base lines generated using the '_prepare_base_line_for_taxes_computation' method.
    /// :param company:             The company owning the base lines.
    /// :param grouping_function:   An optional function taking a base line as parameter and returning a grouping key
    ///                             being the way the base lines will be aggregated all together.
    ///                             By default, the base lines will be aggregated by taxes.
    /// :param aggregate_function:  An optional function taking the 2 base lines as parameter to be aggregated together.
    ///     (account_tax.py:4143)
    pub(crate) async fn _turn_removed_taxes_into_new_base_lines(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let base_lines: Value = util::required(&mut p, "base_lines")?;
        let _company: Value = util::required(&mut p, "company")?;
        let grouping_function: Value = p.get("grouping_function", Value::Bool(false))?;
        let aggregate_function: Value = p.get("aggregate_function", Value::Bool(false))?;
        p.done()?;
        // The two functions are Python callables: they cannot travel through
        // the dynamic-call convention, only `None` is accepted here.
        if grouping_function.is_truthy() || aggregate_function.is_truthy() {
            todo!(
                "TODO(port): account_tax.py:4144 the callable grouping_function/aggregate_function \
                 cannot travel through the dynamic-call convention (needs a callable convention \
                 with the caller units)"
            );
        }
        Ok(Value::from_vec(
            turn_removed_taxes_into_new_base_lines(recs, &util::value_list(&base_lines)?, None, None).await?,
        )
        .into())
    }
}

/// The body of `_turn_removed_taxes_into_new_base_lines`.
pub(crate) async fn turn_removed_taxes_into_new_base_lines(
    recs: &Records,
    base_lines: &[Value],
    grouping_function: Option<util::UserGrouping<'_>>,
    aggregate_function: Option<util::UserAggregate<'_>>,
) -> OdooResult<Vec<Value>> {
    let mut extra_base_lines: Vec<Value> = Vec::new();
    for base_line in base_lines {
        // extra_base_lines += base_line['removed_taxes_data_base_lines']
        extra_base_lines.extend(util::req_list(util::as_obj(base_line)?, "removed_taxes_data_base_lines")?);
    }
    super::reduce::reduce_base_lines_with_grouping_function(
        recs,
        &extra_base_lines,
        grouping_function,
        aggregate_function,
        None,
        // computation_key is not passed by the Python call
        &Value::Null,
    )
    .await
}

// ---------------------------------------------------------------------------
// `_dispatch_global_discount_lines` (account_tax.py:4166-4231)
// ---------------------------------------------------------------------------

method! {
    /// `_dispatch_global_discount_lines(base_lines, company)`: dispatch the
    /// global discount lines present inside the base_lines passed as parameter
    /// across the others under the 'discount_base_lines' key.
    ///
    /// [!] Only added python-side.
    ///
    /// :param base_lines:  A list of base lines generated using the '_prepare_base_line_for_taxes_computation' method.
    /// :param company:     The company owning the base lines.
    /// :return:            New base lines without any global discount but sub-lines added under the 'discount_base_lines' key.
    ///     (account_tax.py:4166)
    pub(crate) async fn _dispatch_global_discount_lines(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let base_lines: Value = util::required(&mut p, "base_lines")?;
        let company: Value = util::required(&mut p, "company")?;
        p.done()?;
        Ok(Value::from_vec(
            dispatch_global_discount_lines(recs, &util::value_list(&base_lines)?, &company).await?,
        )
        .into())
    }
}

/// The body of `_dispatch_global_discount_lines`: returns the new base lines.
pub(crate) async fn dispatch_global_discount_lines(
    recs: &Records,
    base_lines: &[Value],
    company: &Value,
) -> OdooResult<Vec<Value>> {
    // Dispatch lines.
    // First, we need to distinguish the mapping between the global discount lines and the others.
    // For now, we only dispatch base on taxes.
    let mut new_base_lines: Vec<Value> = Vec::new();
    // discount_data_per_taxes keyed by the filtered taxes recordset — the port
    // keys by the canonical JSON of the ids, in insertion order; the lists hold
    // the positions into `new_base_lines` (the Python dicts are shared).
    let mut discount_data_per_taxes: Vec<(String, (Vec<usize>, Vec<usize>))> = Vec::new();
    let mut dispatched_neg_base_lines: Vec<usize> = Vec::new();

    for base_line in base_lines {
        let bl = util::as_obj(base_line)?;
        let taxes_data = util::req_list(util::as_obj(&util::req(bl, "tax_details")?)?, "taxes_data")?;

        // Get all the taxes flattened: taxes += gb_tax_data['tax'] (concat)
        let mut taxes: Vec<i64> = Vec::new();
        for gb_tax_data in &taxes_data {
            let gb = util::as_obj(gb_tax_data)?;
            taxes.extend(util::ids_of_value(&util::req(gb, "tax")?)?);
        }
        // taxes = taxes.filtered(lambda tax: tax._can_be_discounted())
        let mut filtered_taxes: Vec<Value> = Vec::new();
        for tax_id in &taxes {
            let tax_recs = recs.model("account.tax").browse(vec![Id::Db(*tax_id)]);
            if super::helpers::can_be_discounted(&tax_recs).await? {
                filtered_taxes.push(Value::Int(*tax_id));
            }
        }
        let key = util::map_key(&Value::from_vec(filtered_taxes.clone()));
        // discount_data = discount_data_per_taxes.setdefault(taxes, {...})
        let position = discount_data_per_taxes.iter().position(|(k, _)| *k == key);
        let entry_position = match position {
            Some(position) => position,
            None => {
                discount_data_per_taxes.push((key, (Vec::new(), Vec::new())));
                discount_data_per_taxes.len() - 1
            }
        };

        // new_base_line = {**base_line, 'discount_base_lines': []}
        let mut new_base_line = base_line.clone();
        new_base_line.insert("discount_base_lines", Value::array());
        let new_position = new_base_lines.len();
        new_base_lines.push(new_base_line);

        // if base_line['special_type'] == 'global_discount': ... else: ...
        let (_, (base_lines_group, discount_base_lines_group)) = &mut discount_data_per_taxes[entry_position];
        if util::req(bl, "special_type")?.py_eq(&v!("global_discount")) {
            discount_base_lines_group.push(new_position);
        } else {
            base_lines_group.push(new_position);
        }
    }

    // Split the discount base line accross the others.
    for (_, (base_lines_group, discount_base_lines_group)) in &discount_data_per_taxes {
        // discount_data['target_factors'] = [{'base_line': base_line, 'factor': base_line['tax_details']['raw_total_excluded_currency']} ...]
        // — the Python dicts alias the base lines of the group; only 'factor'
        // is read by _split_base_line, so the port passes the factors alone.
        let mut factors: Vec<f64> = Vec::new();
        for &position in base_lines_group {
            let bl = util::as_obj(&new_base_lines[position])?;
            factors.push(util::req_float(
                util::as_obj(&util::req(bl, "tax_details")?)?,
                "raw_total_excluded_currency",
            )?);
        }
        // if discount_data['target_factors']: ... else: continue
        if factors.is_empty() {
            continue;
        }
        dispatched_neg_base_lines.extend(discount_base_lines_group.iter().copied());
        let target_factors: Vec<Value> = factors.iter().map(|factor| v!({"factor": Value::from(*factor)})).collect();

        for &discount_position in discount_base_lines_group {
            // splitted_base_lines = self._split_base_line(
            //     base_line=discount_base_line, company=company, target_factors=discount_data['target_factors'])
            let splitted_base_lines = split_base_line(
                recs,
                &new_base_lines[discount_position],
                company,
                &Value::from_vec(target_factors.clone()),
                None,
            )
            .await?;
            // for base_line, new_base_line in zip(discount_data['base_lines'], splitted_base_lines):
            //     base_line['discount_base_lines'].append(new_base_line)
            for (new_base_line, &base_position) in splitted_base_lines.iter().zip(base_lines_group.iter()) {
                let bl = util::as_obj_mut(&mut new_base_lines[base_position])?;
                let mut discount_base_lines = util::req_list(bl, "discount_base_lines")?;
                discount_base_lines.push(new_base_line.clone());
                bl.insert("discount_base_lines".to_string(), Value::from_vec(discount_base_lines));
            }
        }
    }

    // return [x for x in new_base_lines if x not in dispatched_neg_base_lines]
    Ok(new_base_lines
        .into_iter()
        .enumerate()
        .filter(|(position, _)| !dispatched_neg_base_lines.contains(position))
        .map(|(_, base_line)| base_line)
        .collect())
}

// ---------------------------------------------------------------------------
// `_squash_global_discount_lines` (account_tax.py:4233-4253)
// ---------------------------------------------------------------------------

method! {
    /// `_squash_global_discount_lines(base_lines, company)`: merge the sub
    /// global discount base lines generated by '_dispatch_global_discount_lines'
    /// into the parent line.
    ///
    /// [!] Only added python-side.
    ///
    /// :param base_lines:  A list of base lines generated using the '_prepare_base_line_for_taxes_computation' method.
    /// :param company:     The company owning the base lines.
    ///     (account_tax.py:4233)
    pub(crate) async fn _squash_global_discount_lines(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut base_lines: Vec<Value> = util::required(&mut p, "base_lines")?;
        let company: Value = util::required(&mut p, "company")?;
        p.done()?;
        squash_global_discount_lines(recs, &mut base_lines, &company).await?;
        // The Python mutates the base lines in place and returns None; the
        // port returns the mutated list (the mutator convention).
        Ok(Value::from_vec(base_lines).into())
    }
}

/// The body of `_squash_global_discount_lines`: mutates the base lines in
/// place, like the Python.
pub(crate) async fn squash_global_discount_lines(
    recs: &Records,
    base_lines: &mut [Value],
    _company: &Value,
) -> OdooResult<()> {
    for base_line in base_lines.iter_mut() {
        let discount_base_lines =
            util::req_list(util::as_obj(base_line)?, "discount_base_lines")?;
        for sub_base_line in &discount_base_lines {
            let tax_details_1 = util::req(util::as_obj(base_line)?, "tax_details")?;
            let tax_details_2 = util::req(util::as_obj(sub_base_line)?, "tax_details")?;
            // base_line['tax_details'] = self._merge_tax_details(tax_details_1=..., tax_details_2=...)
            let merged = merge_tax_details(recs, &tax_details_1, &tax_details_2).await?;
            util::set_field(base_line, "tax_details", Value::Object(merged))?;
        }
    }

    // self._fix_base_lines_tax_details_on_manual_tax_amounts(
    //     base_lines=[base_line for base_line in base_lines if base_line['discount_base_lines']],
    //     company=company)
    let mut positions: Vec<usize> = Vec::new();
    for (position, base_line) in base_lines.iter().enumerate() {
        let bl = util::as_obj(base_line)?;
        if util::req(bl, "discount_base_lines")?.is_truthy() {
            positions.push(position);
        }
    }
    for position in positions {
        fix_one_base_line(&mut base_lines[position], None).await?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// `_dispatch_return_of_merchandise_lines` (account_tax.py:4255-4352)
// ---------------------------------------------------------------------------

method! {
    /// `_dispatch_return_of_merchandise_lines(base_lines, company)`: dispatch
    /// the return of merchandise lines present inside the base_lines passed as
    /// parameter across the others under the 'return_of_merchandise_base_lines' key.
    /// What we call a return of merchandise is when the negative line matches exactly the parent line but has a negative quantity.
    /// So if you have 2 base lines, one with a quantity of 3 and the other with a quantity of -1, this method tries to reduce the
    /// quantity instead of considering the negative lines as a discount.
    ///
    /// [!] Only added python-side.
    ///
    /// :param base_lines:  A list of base lines generated using the '_prepare_base_line_for_taxes_computation' method.
    /// :param company:     The company owning the base lines.
    /// :return:            New base lines without any return of merchandise but sub-lines added under the 'return_of_merchandise_base_lines' key.
    ///     (account_tax.py:4255)
    pub(crate) async fn _dispatch_return_of_merchandise_lines(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let base_lines: Value = util::required(&mut p, "base_lines")?;
        let company: Value = util::required(&mut p, "company")?;
        p.done()?;
        Ok(Value::from_vec(
            dispatch_return_of_merchandise_lines(recs, &util::value_list(&base_lines)?, &company).await?,
        )
        .into())
    }
}

/// The (plus base line position, quantity to dispatch) of one target factor.
struct ReturnFactor {
    plus_position: usize,
    quantity_to_dispatch: f64,
}

/// The body of `_dispatch_return_of_merchandise_lines`: returns the new base
/// lines.
pub(crate) async fn dispatch_return_of_merchandise_lines(
    recs: &Records,
    base_lines: &[Value],
    company: &Value,
) -> OdooResult<Vec<Value>> {
    let mut new_base_lines: Vec<Value> = Vec::new();
    // mapping[key] = {'+': [...], '-': [...]} — the port keys by the canonical
    // JSON of the frozendict, in insertion order; the lists hold the positions
    // into `new_base_lines` (the Python dicts are shared).
    let mut mapping: Vec<(String, (Vec<usize>, Vec<usize>))> = Vec::new();
    let mut dispatched_neg_base_lines: Vec<usize> = Vec::new();

    for base_line in base_lines {
        let bl = util::as_obj(base_line)?;
        // new_base_line = {**base_line, 'return_of_merchandise_base_lines': []}
        let mut new_base_line = base_line.clone();
        new_base_line.insert("return_of_merchandise_base_lines", Value::array());
        let new_position = new_base_lines.len();
        new_base_lines.push(new_base_line);

        // if not base_line['product_id'] or base_line['quantity'] == 0.0: continue
        let product_id = util::req(bl, "product_id")?;
        let quantity = util::req_float(bl, "quantity")?;
        if !product_id.is_truthy() || quantity == 0.0 {
            continue;
        }

        // key = frozendict({
        //     'tax_ids': base_line['tax_ids'].ids,
        //     'product': base_line['product_id'].id,
        //     'price_unit': base_line['price_unit'],
        //     'discount': base_line['discount'],
        // })
        let tax_ids = util::ids_of_value(&util::req(bl, "tax_ids")?)?;
        let key_value = vals! {
            "tax_ids": Value::from_vec(tax_ids.into_iter().map(Value::Int).collect::<Vec<_>>()),
            "product": product_id,
            "price_unit": Value::from(util::req_float(bl, "price_unit")?),
            "discount": Value::from(util::req_float(bl, "discount")?),
        };
        let key = util::map_key(&Value::Object(key_value));

        // is_negative = base_line['tax_details']['raw_total_excluded_currency'] < 0.0
        let is_negative = util::req_float(
            util::as_obj(&util::req(bl, "tax_details")?)?,
            "raw_total_excluded_currency",
        )? < 0.0;
        let position = mapping.iter().position(|(k, _)| *k == key);
        let entry_position = match position {
            Some(position) => position,
            None => {
                mapping.push((key, (Vec::new(), Vec::new())));
                mapping.len() - 1
            }
        };
        let (_, (plus, minus)) = &mut mapping[entry_position];
        if is_negative {
            minus.push(new_position);
        } else {
            plus.push(new_position);
        }
    }

    let quantities: Vec<f64> = new_base_lines
        .iter()
        .map(|base_line| {
            base_line
                .as_object()
                .and_then(|bl| bl.get("quantity"))
                .and_then(Value::to_f64)
                .unwrap_or(0.0)
        })
        .collect();
    // A snapshot of the quantities: nothing mutates quantity during the
    // dispatch, so it equals the lazy reads of the Python (the sort keys and
    // the target factors read it while the loop mutates the other keys).
    let quantity_of = |position: usize| quantities[position];

    // for signed_base_lines in mapping.values():
    for (_, (plus_positions, minus_positions)) in &mapping {
        // plus_base_lines = sorted(signed_base_lines['+'], key=lambda base_line: -base_line['quantity'])
        let mut plus: Vec<usize> = plus_positions.clone();
        plus.sort_by(|&a, &b| {
            (-quantity_of(b))
                .partial_cmp(&(-quantity_of(a)))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        // neg_base_lines = sorted(signed_base_lines['-'], key=lambda base_line: base_line['quantity'])
        let mut neg: Vec<usize> = minus_positions.clone();
        neg.sort_by(|&a, &b| {
            quantity_of(a)
                .partial_cmp(&quantity_of(b))
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        let mut plus_index = 0usize;
        let mut neg_index = 0usize;
        let mut plus_base_line: Option<usize> = None;
        let mut plus_base_line_quantity: Option<f64> = None;
        let mut neg_base_line: Option<usize> = None;
        let mut neg_base_line_quantity: Option<f64> = None;
        // target_factors_per_neg_base_line: one entry per fetched negative
        // line, in fetch order (== the order of `neg`)
        let mut target_factors_per_neg_base_line: Vec<Vec<ReturnFactor>> = Vec::new();
        loop {
            // if not neg_base_line or not neg_base_line_quantity:
            let need_neg = neg_base_line.is_none()
                || !neg_base_line_quantity.map(|quantity| quantity != 0.0).unwrap_or(false);
            if need_neg {
                match neg.get(neg_index) {
                    Some(&position) => {
                        neg_index += 1;
                        neg_base_line = Some(position);
                        neg_base_line_quantity = Some(quantity_of(position).abs());
                        target_factors_per_neg_base_line.push(Vec::new());
                    }
                    None => break,
                }
            }

            // if not plus_base_line or not plus_base_line_quantity:
            let need_plus = plus_base_line.is_none()
                || !plus_base_line_quantity.map(|quantity| quantity != 0.0).unwrap_or(false);
            if need_plus {
                match plus.get(plus_index) {
                    Some(&position) => {
                        plus_index += 1;
                        plus_base_line = Some(position);
                        plus_base_line_quantity = Some(quantity_of(position).abs());
                    }
                    None => break,
                }
            }

            // quantity_to_dispatch = min(neg_base_line_quantity, plus_base_line_quantity)
            let quantity_to_dispatch = neg_base_line_quantity
                .unwrap_or(0.0)
                .min(plus_base_line_quantity.unwrap_or(0.0));
            // target_factors.append({
            //     'factor': quantity_to_dispatch / abs(neg_base_line['quantity']),
            //     'quantity_to_dispatch': quantity_to_dispatch,
            //     'plus_base_line': plus_base_line,
            //     'quantity': -quantity_to_dispatch,
            // })
            target_factors_per_neg_base_line.last_mut().expect("fetched above").push(ReturnFactor {
                plus_position: plus_base_line.expect("fetched above"),
                quantity_to_dispatch,
            });
            plus_base_line_quantity = Some(plus_base_line_quantity.unwrap_or(0.0) - quantity_to_dispatch);
            neg_base_line_quantity = Some(neg_base_line_quantity.unwrap_or(0.0) - quantity_to_dispatch);
        }

        // def populate_function(base_line, target_factor, kwargs):
        //     kwargs['price_unit'] = base_line['price_unit']
        //     kwargs['quantity'] = -target_factor['quantity_to_dispatch']
        let populate_function =
            |base_line: &Value, target_factor: &Value, kwargs: &mut Object| -> OdooResult<()> {
                kwargs.insert(
                    "price_unit".to_string(),
                    util::req(util::as_obj(base_line)?, "price_unit")?,
                );
                kwargs.insert(
                    "quantity".to_string(),
                    Value::from(-util::req_float(util::as_obj(target_factor)?, "quantity_to_dispatch")?),
                );
                Ok(())
            };

        // for target_factors, neg_base_line in zip(target_factors_per_neg_base_line, neg_base_lines):
        for (factors, &neg_position) in target_factors_per_neg_base_line.iter().zip(neg.iter()) {
            if factors.is_empty() {
                continue;
            }
            dispatched_neg_base_lines.push(neg_position);
            // The Python target_factors dicts carry 'factor', 'quantity_to_dispatch',
            // 'plus_base_line' (an alias unused by populate_function) and 'quantity'.
            let target_factors: Vec<Value> = factors
                .iter()
                .map(|factor| {
                    v!({
                        "factor": Value::from(factor.quantity_to_dispatch / quantity_of(neg_position).abs()),
                        "quantity_to_dispatch": Value::from(factor.quantity_to_dispatch),
                        "quantity": Value::from(-factor.quantity_to_dispatch),
                    })
                })
                .collect();
            let splitted_base_lines = split_base_line(
                recs,
                &new_base_lines[neg_position],
                company,
                &Value::from_vec(target_factors),
                Some(&populate_function),
            )
            .await?;
            // for target_factor, new_base_line in zip(target_factors, splitted_base_lines):
            //     target_factor['plus_base_line']['return_of_merchandise_base_lines'].append(new_base_line)
            for (factor, new_base_line) in factors.iter().zip(splitted_base_lines.into_iter()) {
                let plus_position = factor.plus_position;
                let bl = util::as_obj_mut(&mut new_base_lines[plus_position])?;
                let mut return_of_merchandise_base_lines =
                    util::req_list(bl, "return_of_merchandise_base_lines")?;
                return_of_merchandise_base_lines.push(new_base_line);
                bl.insert(
                    "return_of_merchandise_base_lines".to_string(),
                    Value::from_vec(return_of_merchandise_base_lines),
                );
            }
        }
    }

    // return [x for x in new_base_lines if x not in dispatched_neg_base_lines]
    Ok(new_base_lines
        .into_iter()
        .enumerate()
        .filter(|(position, _)| !dispatched_neg_base_lines.contains(position))
        .map(|(_, base_line)| base_line)
        .collect())
}

// ---------------------------------------------------------------------------
// `_squash_return_of_merchandise_lines` (account_tax.py:4354-4375)
// ---------------------------------------------------------------------------

method! {
    /// `_squash_return_of_merchandise_lines(base_lines, company)`: merge the
    /// sub return of merchandise base lines generated by
    /// '_dispatch_return_of_merchandise_lines' into the parent line.
    ///
    /// [!] Only added python-side.
    ///
    /// :param base_lines:  A list of base lines generated using the '_prepare_base_line_for_taxes_computation' method.
    /// :param company:     The company owning the base lines.
    ///     (account_tax.py:4354)
    pub(crate) async fn _squash_return_of_merchandise_lines(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut base_lines: Vec<Value> = util::required(&mut p, "base_lines")?;
        let company: Value = util::required(&mut p, "company")?;
        p.done()?;
        squash_return_of_merchandise_lines(recs, &mut base_lines, &company).await?;
        // The Python mutates the base lines in place and returns None; the
        // port returns the mutated list (the mutator convention).
        Ok(Value::from_vec(base_lines).into())
    }
}

/// The body of `_squash_return_of_merchandise_lines`: mutates the base lines
/// in place, like the Python.
pub(crate) async fn squash_return_of_merchandise_lines(
    recs: &Records,
    base_lines: &mut [Value],
    _company: &Value,
) -> OdooResult<()> {
    for base_line in base_lines.iter_mut() {
        let return_of_merchandise_base_lines =
            util::req_list(util::as_obj(base_line)?, "return_of_merchandise_base_lines")?;
        for sub_base_line in &return_of_merchandise_base_lines {
            let tax_details_1 = util::req(util::as_obj(base_line)?, "tax_details")?;
            let tax_details_2 = util::req(util::as_obj(sub_base_line)?, "tax_details")?;
            // base_line['tax_details'] = self._merge_tax_details(tax_details_1=..., tax_details_2=...)
            let merged = merge_tax_details(recs, &tax_details_1, &tax_details_2).await?;
            util::set_field(base_line, "tax_details", Value::Object(merged))?;
            // base_line['quantity'] += sub_base_line['quantity']
            let sub_quantity = util::req_float(util::as_obj(sub_base_line)?, "quantity")?;
            util::add_field(base_line, "quantity", sub_quantity)?;
        }
    }

    // self._fix_base_lines_tax_details_on_manual_tax_amounts(
    //     base_lines=[base_line for base_line in base_lines if base_line['return_of_merchandise_base_lines']],
    //     company=company)
    let mut positions: Vec<usize> = Vec::new();
    for (position, base_line) in base_lines.iter().enumerate() {
        let bl = util::as_obj(base_line)?;
        if util::req(bl, "return_of_merchandise_base_lines")?.is_truthy() {
            positions.push(position);
        }
    }
    for position in positions {
        fix_one_base_line(&mut base_lines[position], None).await?;
    }
    Ok(())
}
