//! The advanced lines manipulation helpers of
//! `odoo/addons/account/models/account_tax.py` lines 3196-3301 (unit
//! account-mdl-account_tax_4): `_can_be_discounted`, `_merge_tax_details` and
//! `_fix_base_lines_tax_details_on_manual_tax_amounts`.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::method::Params;
use odoo_orm::prelude::*;

use super::util;

// ---------------------------------------------------------------------------
// `_can_be_discounted` (account_tax.py:3196-3205)
// ---------------------------------------------------------------------------

method! {
    /// `_can_be_discounted()`: detect if a tax is affected by the discount.
    ///
    /// [!] Mirror of the same method in account_tax.js.
    /// PLZ KEEP BOTH METHODS CONSISTENT WITH EACH OTHERS.
    ///
    /// :return: A boolean. (account_tax.py:3196)
    pub(crate) async fn _can_be_discounted(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Value::from(can_be_discounted(recs).await?).into())
    }
}

/// The body of `_can_be_discounted` on a tax recordset: `self.ensure_one()`,
/// `return self.amount_type not in ('fixed', 'code')`.
pub(crate) async fn can_be_discounted(recs: &Records) -> OdooResult<bool> {
    recs.ensure_one()?;
    let amount_type = recs.get("amount_type").await?;
    Ok(!matches!(amount_type.as_str(), Some("fixed") | Some("code")))
}

// ---------------------------------------------------------------------------
// `_merge_tax_details` (account_tax.py:3207-3259)
// ---------------------------------------------------------------------------

method! {
    /// `_merge_tax_details(tax_details_1, tax_details_2)`: helper merging 2
    /// tax details together coming from base lines.
    ///
    /// [!] Mirror of the same method in account_tax.js.
    /// PLZ KEEP BOTH METHODS CONSISTENT WITH EACH OTHERS.
    ///
    /// :param tax_details_1: First tax details.
    /// :param tax_details_2: Second tax details.
    /// :return: A new tax details combining the 2 passed as parameter.
    ///     (account_tax.py:3207)
    pub(crate) async fn _merge_tax_details(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let tax_details_1: Value = util::required(&mut p, "tax_details_1")?;
        let tax_details_2: Value = util::required(&mut p, "tax_details_2")?;
        p.done()?;
        Ok(Value::Object(merge_tax_details(recs, &tax_details_1, &tax_details_2).await?).into())
    }
}

/// The body of `_merge_tax_details`: returns the merged tax details dict.
pub(crate) async fn merge_tax_details(
    recs: &Records,
    tax_details_1: &Value,
    tax_details_2: &Value,
) -> OdooResult<Object> {
    let _ = recs;
    let td1 = util::as_obj(tax_details_1)?;
    let td2 = util::as_obj(tax_details_2)?;
    let mut results = Object::new();

    // results = {f'{prefix}{field}{suffix}': tax_details_1[...] + tax_details_2[...]
    //            for prefix in ('raw_', '') for field in ('total_excluded', 'total_included')
    //            for suffix in ('_currency', '')}
    for prefix in ["raw_", ""] {
        for field in ["total_excluded", "total_included"] {
            for suffix in ["_currency", ""] {
                let key = format!("{prefix}{field}{suffix}");
                let sum = util::req_float(td1, &key)? + util::req_float(td2, &key)?;
                results.insert(key, Value::from(sum));
            }
        }
    }
    for suffix in ["_currency", ""] {
        let field = format!("delta_total_excluded{suffix}");
        let sum = util::req_float(td1, &field)? + util::req_float(td2, &field)?;
        results.insert(field, Value::from(sum));
    }

    // agg_taxes_data: the Python dict is keyed by the tax record; the port
    // keys it by the canonical JSON of the tax id, in insertion order.
    let mut agg_taxes_data: Vec<(String, Object)> = Vec::new();
    for tax_details in [tax_details_1, tax_details_2] {
        for tax_data in util::value_list(&util::req(util::as_obj(tax_details)?, "taxes_data")?)? {
            let td = util::as_obj(&tax_data)?;
            let tax = util::req(td, "tax")?;
            let key = util::map_key(&tax);
            if let Some((_, agg)) = agg_taxes_data.iter_mut().find(|(k, _)| *k == key) {
                for prefix in ["raw_", ""] {
                    for suffix in ["_currency", ""] {
                        for field in ["base_amount", "tax_amount"] {
                            let field_with_prefix = format!("{prefix}{field}{suffix}");
                            let current = util::req_float(agg, &field_with_prefix)?;
                            agg.insert(
                                field_with_prefix.clone(),
                                Value::from(current + util::req_float(td, &field_with_prefix)?),
                            );
                        }
                    }
                }
            } else {
                let tax_data_obj = util::as_obj(&tax_data)?.clone();
                agg_taxes_data.push((key, tax_data_obj));
            }
        }
    }

    // In case there is some taxes that are in tax_details_1 but not on tax_details_2,
    // we have to shift manually the base amount. It happens with fixed taxes in which the base
    // is meaningless but still used in the computations.
    let taxes_data_in_2: Vec<String> = util::value_list(&util::req(td2, "taxes_data")?)?
        .iter()
        .map(|tax_data| Ok(util::map_key(&util::req(util::as_obj(tax_data)?, "tax")?)))
        .collect::<OdooResult<Vec<_>>>()?;
    let not_discountable_taxes: Vec<String> = util::value_list(&util::req(td1, "taxes_data")?)?
        .iter()
        .map(|tax_data| Ok(util::map_key(&util::req(util::as_obj(tax_data)?, "tax")?)))
        .collect::<OdooResult<Vec<_>>>()?
        .into_iter()
        .filter(|key| !taxes_data_in_2.contains(key))
        .collect();
    for (_, tax_data) in agg_taxes_data.iter_mut() {
        let tax = util::req(tax_data, "tax")?;
        if not_discountable_taxes.contains(&util::map_key(&tax)) {
            for suffix in ["_currency", ""] {
                for prefix in ["raw_", ""] {
                    let field = format!("{prefix}base_amount{suffix}");
                    let current = util::req_float(tax_data, &field)?;
                    let other = util::req_float(td2, &format!("{prefix}total_excluded{suffix}"))?;
                    tax_data.insert(field, Value::from(current + other));
                }
                let field = format!("base_amount{suffix}");
                let current = util::req_float(tax_data, &field)?;
                let other = util::req_float(td2, &format!("delta_total_excluded{suffix}"))?;
                tax_data.insert(field, Value::from(current + other));
            }
        }
    }

    // results['taxes_data'] = list(agg_taxes_data.values())
    let taxes_data: Vec<Value> = agg_taxes_data.into_iter().map(|(_, td)| Value::Object(td)).collect();
    results.insert("taxes_data".to_string(), Value::from_vec(taxes_data));
    Ok(results)
}

// ---------------------------------------------------------------------------
// `_fix_base_lines_tax_details_on_manual_tax_amounts` (account_tax.py:3261-3301)
// ---------------------------------------------------------------------------

method! {
    /// `_fix_base_lines_tax_details_on_manual_tax_amounts(base_lines, company, filter_function=None)`:
    /// store the tax details into manual_tax_amounts to fix the results.
    ///
    /// [!] Mirror of the same method in account_tax.js.
    /// PLZ KEEP BOTH METHODS CONSISTENT WITH EACH OTHERS.
    ///
    /// :param base_lines:      A list of base lines generated using the '_prepare_base_line_for_taxes_computation' method.
    /// :param company:         The company owning the base lines.
    /// :param filter_function: An optional function taking <base_line, tax_data> as parameter and telling which tax will have
    ///                         its amounts stored. (account_tax.py:3261)
    pub(crate) async fn _fix_base_lines_tax_details_on_manual_tax_amounts(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut base_lines: Vec<Value> = util::required(&mut p, "base_lines")?;
        let _company: Value = util::required(&mut p, "company")?;
        let filter_function: Value = p.get("filter_function", Value::Bool(false))?;
        p.done()?;
        // `filter_function` is a Python callable: it cannot travel through the
        // dynamic-call convention, only `None` is accepted here.
        let filter_function = if filter_function.is_truthy() {
            todo!(
                "TODO(port): account_tax.py:3293 the callable filter_function cannot travel through \
                 the dynamic-call convention (needs a callable convention with the caller units)"
            );
        } else {
            None
        };
        fix_base_lines_tax_details_on_manual_tax_amounts(&mut base_lines, filter_function).await?;
        // The Python mutates the base lines in place and returns None; the
        // port returns the mutated list (the mutator convention, see the
        // module documentation of `account_tax_4`).
        Ok(Value::from_vec(base_lines).into())
    }
}

/// The body of `_fix_base_lines_tax_details_on_manual_tax_amounts`: mutates
/// the base lines in place, like the Python.
pub(crate) async fn fix_base_lines_tax_details_on_manual_tax_amounts(
    base_lines: &mut [Value],
    filter_function: Option<util::UserPredicate2<'_>>,
) -> OdooResult<()> {
    for base_line in base_lines.iter_mut() {
        fix_one_base_line(base_line, filter_function).await?;
    }
    Ok(())
}

/// `_fix_base_lines_tax_details_on_manual_tax_amounts` on one base line.
pub(crate) async fn fix_one_base_line(
    base_line: &mut Value,
    filter_function: Option<util::UserPredicate2<'_>>,
) -> OdooResult<()> {
    let tax_details = {
        let bl = util::as_obj(base_line)?;
        util::req(bl, "tax_details")?
    };
    let taxes_data = util::req_list(util::as_obj(&tax_details)?, "taxes_data")?;

    // base_line['manual_total_excluded_currency'] = tax_details['total_excluded_currency']
    //     + tax_details['delta_total_excluded_currency']
    let td = util::as_obj(&tax_details)?;
    let manual_total_excluded_currency =
        util::req_float(td, "total_excluded_currency")? + util::req_float(td, "delta_total_excluded_currency")?;
    // base_line['manual_total_excluded'] = tax_details['total_excluded'] + tax_details['delta_total_excluded']
    let manual_total_excluded =
        util::req_float(td, "total_excluded")? + util::req_float(td, "delta_total_excluded")?;
    base_line.insert("manual_total_excluded_currency", Value::from(manual_total_excluded_currency));
    base_line.insert("manual_total_excluded", Value::from(manual_total_excluded));
    base_line.insert("manual_tax_amounts", Value::object());

    for tax_data in &taxes_data {
        let td = util::as_obj(tax_data)?;
        if util::req(td, "is_reverse_charge")?.is_truthy() {
            continue;
        }
        // tax_id_str = str(tax.id)
        let tax = util::req(td, "tax")?;
        let tax_id_str = util::str_of_id(&tax)?;
        // base_line['manual_tax_amounts'][tax_id_str] = {}
        {
            let amounts = manual_tax_amounts_mut(base_line)?;
            amounts.insert(tax_id_str.clone(), Value::object());
        }
        if let Some(filter_function) = filter_function {
            if !filter_function(base_line, tax_data)? {
                continue;
            }
        }
        // base_line['manual_tax_amounts'][tax_id_str] = {
        //     'tax_amount_currency': tax_data['tax_amount_currency'],
        //     'tax_amount': tax_data['tax_amount'],
        //     'base_amount_currency': tax_data['base_amount_currency'],
        //     'base_amount': tax_data['base_amount'],
        // }
        let amounts = vals! {
            "tax_amount_currency": util::req(td, "tax_amount_currency")?,
            "tax_amount": util::req(td, "tax_amount")?,
            "base_amount_currency": util::req(td, "base_amount_currency")?,
            "base_amount": util::req(td, "base_amount")?,
        };
        let manual = manual_tax_amounts_mut(base_line)?;
        manual.insert(tax_id_str, Value::Object(amounts));
    }
    Ok(())
}

/// The `base_line['manual_tax_amounts']` dict, mutably (the key is always set
/// by [`fix_one_base_line`] before).
fn manual_tax_amounts_mut(base_line: &mut Value) -> OdooResult<&mut Object> {
    base_line
        .as_object_mut()
        .and_then(|bl| bl.get_mut("manual_tax_amounts"))
        .and_then(|value| value.as_object_mut())
        .ok_or_else(|| OdooError::internal("base line has no 'manual_tax_amounts' dict"))
}
