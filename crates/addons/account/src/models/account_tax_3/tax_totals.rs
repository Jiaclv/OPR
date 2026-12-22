//! The tax totals summary of `account.tax`
//! (`odoo/addons/account/models/account_tax.py` lines 2764-3053):
//! `_get_tax_totals_summary` — compute the tax totals details for the
//! business documents. Mirror of the same method in account_tax.js; PLZ KEEP
//! BOTH METHODS CONSISTENT WITH EACH OTHERS.
//!
//! The base lines must have been through `_add_tax_details_in_base_lines`
//! and `_round_base_lines_tax_details` first. The cash-rounding argument is
//! an `account.cash.rounding` (ids — contract §14).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::aggregate::{aggregate_base_lines_aggregated_values, aggregate_base_lines_tax_details, Grouping};
use super::{
    currency_is_zero, currency_recs, currency_round, ids_of_value, m2o_id_of, req_f64, req_object, req_object_mut,
    req_value, tax_details_of, taxes_data_of,
};
use odoo_tools::float_utils::{float_repr, float_round, RoundingMethod};

/// `_("Untaxed Amount")` — the label of the default subtotal.
const UNTAXED_AMOUNT_SUBTOTAL_LABEL: &str = "Untaxed Amount";

/// The float rounding method named by an `account.cash.rounding` (Python
/// passes the selection string to `float_round`, which raises `ValueError`
/// on an unknown one).
fn rounding_method_of(name: &str) -> OdooResult<RoundingMethod> {
    match name {
        "UP" => Ok(RoundingMethod::Up),
        "DOWN" => Ok(RoundingMethod::Down),
        "HALF-UP" => Ok(RoundingMethod::HalfUp),
        "HALF-DOWN" => Ok(RoundingMethod::HalfDown),
        "HALF-EVEN" => Ok(RoundingMethod::HalfEven),
        _ => Err(OdooError::internal(format!(
            "ValueError: invalid rounding_method {name:?}"
        ))),
    }
}

method! {
    /// `_get_tax_totals_summary(self, base_lines, currency, company,
    /// cash_rounding=None)` — `@api.model` (account_tax.py:2765).
    ///
    /// Don't forget to call '_add_tax_details_in_base_lines' and
    /// '_round_base_lines_tax_details' before calling this method.
    ///
    /// :param base_lines:  A list of base lines generated using the
    ///                     '_prepare_base_line_for_taxes_computation' method.
    /// :param currency:    The tax totals is only available when all base
    ///                     lines share the same currency. Since the tax
    ///                     totals can be computed when there is no base line
    ///                     at all, a currency must be specified explicitely
    ///                     for that case (ids — contract §14).
    /// :param company:     The company owning the base lines (ids).
    /// :param cash_rounding: A optional account.cash.rounding (ids). When
    ///                     specified, the delta base amount added to perform
    ///                     the cash rounding is specified in the results.
    /// :return: A dictionary containing:
    ///     currency_id:                            The id of the currency used.
    ///     currency_pd:                            The currency rounding.
    ///     company_currency_id:                    The id of the company's currency used.
    ///     company_currency_pd:                    The company's currency rounding.
    ///     has_tax_groups:                         Flag indicating if there is at least one involved tax group.
    ///     same_tax_base:                          Flag indicating the base amount of all tax groups are the same.
    ///     base_amount_currency / base_amount:     The untaxed amount.
    ///     tax_amount_currency / tax_amount:       The tax amount.
    ///     total_amount_currency / total_amount:   The total amount.
    ///     cash_rounding_base_amount_currency:     The delta added by 'cash_rounding'
    ///                                             (only when an amount is added).
    ///     cash_rounding_base_amount:              Same, in local currency.
    ///     has_biggest_tax_cash_rounding:          Flag indicating the delta added by
    ///                                             'cash_rounding' has been added to the tax
    ///                                             group having the biggest tax amount.
    ///     subtotals:                              A list of subtotal (like "Untaxed Amount"),
    ///                                             each one being a python dictionary containing
    ///                                             base_amount_currency, base_amount,
    ///                                             tax_amount_currency, tax_amount and tax_groups,
    ///                                             one per tax group, containing: id, group_name,
    ///                                             group_label, involved_tax_ids,
    ///                                             base_amount_currency, base_amount,
    ///                                             tax_amount_currency, tax_amount,
    ///                                             display_base_amount_currency,
    ///                                             display_base_amount,
    ///                                             non_deductible_tax_amount_currency (only with
    ///                                             'non_deductible' base lines),
    ///                                             non_deductible_tax_amount.
    pub async fn _get_tax_totals_summary(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let base_lines: Value = p.get("base_lines", Value::Bool(false))?;
        let currency_value: Value = p.get("currency", Value::Bool(false))?;
        let company_value: Value = p.get("company", Value::Bool(false))?;
        let cash_rounding_value: Value = p.get("cash_rounding", Value::Bool(false))?;
        p.done()?;
        let currency = currency_recs(recs, &currency_value);
        let company = recs.model("res.company").browse(ids_of_value(&company_value));
        let cash_rounding = recs
            .model("account.cash.rounding")
            .browse(ids_of_value(&cash_rounding_value));
        let mut lines = Vec::new();
        for item in base_lines.as_slice().unwrap_or(&[]) {
            lines.push(req_object(item, "base_lines entry")?.clone());
        }
        let summary = get_tax_totals_summary(recs, &lines, &currency, &company, &cash_rounding).await?;
        Ok(Ret::Value(Value::Object(summary)))
    }
}

/// One aggregated tax-group entry kept between the tax-group loop and the
/// subtotal building (Python iterates `values_per_grouping_key.items()`
/// directly; the port keeps the sorted view).
#[derive(Clone)]
struct TaxGroupValues {
    group_key: Value,
    values: Object,
    /// The `base_line_x_taxes_data` pairs (a base line and its aggregated
    /// taxes data), as the `Value` shape Python keeps.
    base_line_x_taxes_data: Vec<Value>,
}

/// The default entry of the `subtotals` defaultdict.
fn default_subtotal() -> Object {
    vals! {
        "tax_groups": Value::Array(Vec::new()),
        "tax_amount_currency": Value::from(0.0),
        "tax_amount": Value::from(0.0),
        "base_amount_currency": Value::from(0.0),
        "base_amount": Value::from(0.0),
    }
}

/// `dict[key] += amount` on a float entry.
fn add_float(object: &mut Object, key: &str, amount: f64) -> OdooResult<()> {
    let current = req_f64(object, key)?;
    object.insert(key.to_string(), Value::from(current + amount));
    Ok(())
}

/// `tax_totals_summary['subtotals']` as a mutable list.
fn subtotals_mut(summary: &mut Object) -> OdooResult<&mut Vec<Value>> {
    summary
        .get_mut("subtotals")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| OdooError::internal("KeyError: tax_totals_summary['subtotals']"))
}

/// The body of `_get_tax_totals_summary`, returning the summary dict.
pub(super) async fn get_tax_totals_summary(
    recs: &Records,
    base_lines: &[Object],
    currency: &Records,
    company: &Records,
    cash_rounding: &Records,
) -> OdooResult<Object> {
    let company_currency = company.recs("currency_id").await?;
    let decimal_places = currency.get("decimal_places").await?.to_i64().unwrap_or(0);
    let tax_model = recs.model("account.tax");

    let mut tax_totals_summary = vals! {
        "currency_id": m2o_id_of(&super::ids_value(currency))?,
        "currency_pd": currency.get("rounding").await?,
        "company_currency_id": m2o_id_of(&super::ids_value(&company_currency))?,
        "company_currency_pd": company_currency.get("rounding").await?,
        "has_tax_groups": Value::Bool(false),
        "subtotals": Value::Array(Vec::new()),
        "base_amount_currency": Value::from(0.0),
        "base_amount": Value::from(0.0),
        "tax_amount_currency": Value::from(0.0),
        "tax_amount": Value::from(0.0),
    };

    // Global tax values (`global_grouping_function` returns `True` for a
    // truthy tax data, `None` otherwise).
    {
        let pairs = aggregate_base_lines_tax_details(recs, base_lines, Grouping::Global).await?;
        let values_per_grouping_key = aggregate_base_lines_aggregated_values(&pairs)?;
        for entry in values_per_grouping_key.values() {
            if entry.key.as_ref().map(Value::is_truthy).unwrap_or(false) {
                let values = &entry.values;
                tax_totals_summary.insert("has_tax_groups".to_string(), Value::Bool(true));
                add_float(&mut tax_totals_summary, "base_amount_currency", req_f64(values, "total_excluded_currency")?)?;
                add_float(&mut tax_totals_summary, "base_amount", req_f64(values, "total_excluded")?)?;
                add_float(&mut tax_totals_summary, "tax_amount_currency", req_f64(values, "tax_amount_currency")?)?;
                add_float(&mut tax_totals_summary, "tax_amount", req_f64(values, "tax_amount")?)?;
            }
        }
    }

    // Tax groups (`tax_group_grouping_function` returns the tax group of the
    // tax, `None` for the falsy tax data).
    let mut subtotals: super::OrderedMap<Object> = super::OrderedMap::new();
    let mut encountered_base_amounts: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut subtotals_order: super::OrderedMap<usize> = super::OrderedMap::new();
    {
        let pairs = aggregate_base_lines_tax_details(recs, base_lines, Grouping::TaxGroup).await?;
        let values_per_grouping_key = aggregate_base_lines_aggregated_values(&pairs)?;
        let mut entries: Vec<TaxGroupValues> = Vec::new();
        for entry in values_per_grouping_key.values() {
            let key = match &entry.key {
                Some(key) if key.is_truthy() => key,
                _ => continue,
            };
            entries.push(TaxGroupValues {
                group_key: key.clone(),
                values: entry.values.clone(),
                base_line_x_taxes_data: req_value(&entry.values, "base_line_x_taxes_data")?
                    .as_slice()
                    .map(|items| items.to_vec())
                    .unwrap_or_default(),
            });
        }
        // `sorted(..., key=lambda values: (values['grouping_key'].sequence,
        //  values['grouping_key'].id))` — a stable sort
        let tax_group_model = recs.model("account.tax.group");
        let mut keys = Vec::with_capacity(entries.len());
        for entry in &entries {
            let group = tax_group_model.browse(ids_of_value(&entry.group_key));
            let sequence = group.get("sequence").await?.to_i64().unwrap_or(0);
            let id = m2o_id_of(&entry.group_key)?.to_i64().unwrap_or(0);
            keys.push((sequence, id));
        }
        let mut order: Vec<usize> = (0..entries.len()).collect();
        order.sort_by(|a, b| keys[*a].cmp(&keys[*b]));
        let sorted_total_per_tax_group: Vec<TaxGroupValues> = order.into_iter().map(|index| entries[index].clone()).collect();

        for (order, values) in sorted_total_per_tax_group.iter().enumerate() {
            let tax_group = tax_group_model.browse(ids_of_value(&values.group_key));

            // Get all involved taxes in the tax group.
            let mut involved_tax_ids: Vec<i64> = Vec::new();
            let mut involved_price_include: std::collections::HashSet<bool> = std::collections::HashSet::new();
            for pair in &values.base_line_x_taxes_data {
                let taxes_data = pair
                    .idx(1)
                    .and_then(Value::as_slice)
                    .map(|items| items.to_vec())
                    .unwrap_or_default();
                for tax_data in taxes_data {
                    let tax_data = req_object(&tax_data, "taxes_data entry")?;
                    let tax_value = req_value(tax_data, "tax")?.clone();
                    for id in super::int_ids_of_value(&tax_value) {
                        if !involved_tax_ids.contains(&id) {
                            involved_tax_ids.push(id);
                        }
                    }
                    involved_price_include.insert(req_value(tax_data, "price_include")?.is_truthy());
                }
            }

            // Compute the display base amounts.
            let mut amount_types: std::collections::HashSet<String> = std::collections::HashSet::new();
            for id in &involved_tax_ids {
                let tax = tax_model.browse(vec![odoo_orm::identifiers::Id::Db(*id)]);
                amount_types.insert(tax.get("amount_type").await?.to_string());
            }
            let all_fixed = amount_types.len() == 1 && amount_types.contains("fixed");
            let all_division_price_included = amount_types.len() == 1
                && amount_types.contains("division")
                && involved_price_include.len() == 1
                && involved_price_include.contains(&true);
            let mut display_base_amount: Option<f64> = None;
            let mut display_base_amount_currency: Option<f64> = None;
            if all_fixed {
                // Python: display_base_amount = False
            } else if all_division_price_included {
                let mut base_amount = 0.0;
                let mut base_amount_currency = 0.0;
                for pair in &values.base_line_x_taxes_data {
                    let base_line = req_object(
                        pair.idx(0).ok_or_else(|| OdooError::internal("KeyError: base_line_x_taxes_data entry"))?,
                        "base_line",
                    )?;
                    let tax_details = tax_details_of(base_line)?;
                    base_amount += req_f64(tax_details, "total_excluded")? + req_f64(tax_details, "delta_total_excluded")?;
                    base_amount_currency +=
                        req_f64(tax_details, "total_excluded_currency")? + req_f64(tax_details, "delta_total_excluded_currency")?;
                    for tax_data in taxes_data_of(base_line)? {
                        let tax_data = req_object(tax_data, "taxes_data entry")?;
                        let tax = tax_model.browse(ids_of_value(req_value(tax_data, "tax")?));
                        if tax.get("amount_type").await? == v!("division") {
                            base_amount_currency += req_f64(tax_data, "tax_amount_currency")?;
                            base_amount += req_f64(tax_data, "tax_amount")?;
                        }
                    }
                }
                display_base_amount = Some(base_amount);
                display_base_amount_currency = Some(base_amount_currency);
            } else {
                display_base_amount = Some(req_f64(&values.values, "base_amount")?);
                display_base_amount_currency = Some(req_f64(&values.values, "base_amount_currency")?);
            }

            // `if display_base_amount_currency is not False`
            if let Some(display_amount) = display_base_amount_currency {
                encountered_base_amounts.insert(float_repr(display_amount, decimal_places)?);
            }

            // Order of the subtotals.
            let preceding_subtotal_value = tax_group.get("preceding_subtotal").await?;
            let preceding_subtotal = if preceding_subtotal_value.is_truthy() {
                preceding_subtotal_value.to_string()
            } else {
                UNTAXED_AMOUNT_SUBTOTAL_LABEL.to_string()
            };
            subtotals_order.entry_or_insert(preceding_subtotal.clone(), order);

            let subtotal = subtotals.entry_or_insert_with(&preceding_subtotal, default_subtotal);
            let mut tax_groups = req_value(subtotal, "tax_groups")?
                .as_slice()
                .map(|items| items.to_vec())
                .unwrap_or_default();
            tax_groups.push(v!({
                "id": m2o_id_of(&values.group_key)?,
                "involved_tax_ids": super::ids_list_value(&involved_tax_ids),
                "tax_amount_currency": req_value(&values.values, "tax_amount_currency")?.clone(),
                "tax_amount": req_value(&values.values, "tax_amount")?.clone(),
                "base_amount_currency": req_value(&values.values, "base_amount_currency")?.clone(),
                "base_amount": req_value(&values.values, "base_amount")?.clone(),
                "display_base_amount_currency": display_base_amount_currency.map(Value::from).unwrap_or(Value::Bool(false)),
                "display_base_amount": display_base_amount.map(Value::from).unwrap_or(Value::Bool(false)),
                "group_name": tax_group.get("name").await?,
                "group_label": tax_group.get("pos_receipt_label").await?,
            }));
            subtotal.insert("tax_groups".to_string(), Value::from_vec(tax_groups));
        }
    }

    // Subtotals.
    if subtotals.is_empty() {
        subtotals.entry_or_insert(UNTAXED_AMOUNT_SUBTOTAL_LABEL, default_subtotal());
    }

    // `ordered_subtotals = sorted(subtotals.items(),
    //  key=lambda item: subtotals_order.get(item[0], 0))` — a stable sort of
    // the insertion-ordered labels by their recorded order (0 by default)
    let mut ordered_labels: Vec<String> = subtotals.keys().cloned().collect();
    ordered_labels.sort_by_key(|label| subtotals_order.get(label).copied().unwrap_or(0));
    let mut accumulated_tax_amount_currency = 0.0;
    let mut accumulated_tax_amount = 0.0;
    for label in &ordered_labels {
        let subtotal = subtotals
            .get_mut(label)
            .ok_or_else(|| OdooError::internal("KeyError: subtotals[label]"))?;
        subtotal.insert("name".to_string(), Value::from(label.as_str()));
        let summary_base_currency = req_f64(&tax_totals_summary, "base_amount_currency")?;
        let summary_base = req_f64(&tax_totals_summary, "base_amount")?;
        subtotal.insert(
            "base_amount_currency".to_string(),
            Value::from(summary_base_currency + accumulated_tax_amount_currency),
        );
        subtotal.insert("base_amount".to_string(), Value::from(summary_base + accumulated_tax_amount));
        for tax_group in req_value(subtotal, "tax_groups")?
            .as_slice()
            .map(|items| items.to_vec())
            .unwrap_or_default()
        {
            let tax_group = req_object(&tax_group, "tax_group")?;
            let group_tax_currency = req_f64(tax_group, "tax_amount_currency")?;
            let group_tax_amount = req_f64(tax_group, "tax_amount")?;
            let subtotal_tax_currency = req_f64(subtotal, "tax_amount_currency")?;
            subtotal.insert(
                "tax_amount_currency".to_string(),
                Value::from(subtotal_tax_currency + group_tax_currency),
            );
            let subtotal_tax_amount = req_f64(subtotal, "tax_amount")?;
            subtotal.insert("tax_amount".to_string(), Value::from(subtotal_tax_amount + group_tax_amount));
            accumulated_tax_amount_currency += group_tax_currency;
            accumulated_tax_amount += group_tax_amount;
        }
        // `tax_totals_summary['subtotals'].append(subtotal)` — Python keeps
        // the same dict object in both places; the port keeps working on the
        // summary's copy and drops the label map below.
        subtotals_mut(&mut tax_totals_summary)?.push(Value::Object(subtotal.clone()));
    }

    // Cash rounding
    let mut cash_rounding_base_amount_currency = 0.0;
    let mut cash_rounding_base_amount = 0.0;
    let cash_rounding_lines: Vec<&Object> = base_lines
        .iter()
        .filter(|base_line| {
            base_line
                .get("special_type")
                .map(|value| value == &v!("cash_rounding"))
                .unwrap_or(false)
        })
        .collect();
    if !cash_rounding_lines.is_empty() {
        for base_line in &cash_rounding_lines {
            let tax_details = tax_details_of(base_line)?;
            cash_rounding_base_amount_currency += req_f64(tax_details, "total_excluded_currency")?;
            cash_rounding_base_amount += req_f64(tax_details, "total_excluded")?;
        }
        tax_totals_summary.insert("cash_rounding_base_amount_currency".to_string(), Value::from(cash_rounding_base_amount_currency));
        tax_totals_summary.insert("cash_rounding_base_amount".to_string(), Value::from(cash_rounding_base_amount));
    } else if !cash_rounding.is_empty() {
        let strategy = cash_rounding.get("strategy").await?.to_string();
        let cash_rounding_pd = cash_rounding.get("rounding").await?.to_f64().unwrap_or(0.0);
        let cash_rounding_method = rounding_method_of(&cash_rounding.get("rounding_method").await?.to_string())?;
        // Round first so cash rounding doesn't inflate a sub-unit float residue.
        let total_amount_currency = currency_round(
            currency,
            req_f64(&tax_totals_summary, "base_amount_currency")? + req_f64(&tax_totals_summary, "tax_amount_currency")?,
        )
        .await?;
        let total_amount = currency_round(
            &company_currency,
            req_f64(&tax_totals_summary, "base_amount")? + req_f64(&tax_totals_summary, "tax_amount")?,
        )
        .await?;
        let expected_total_amount_currency =
            float_round(total_amount_currency, None, Some(cash_rounding_pd), cash_rounding_method)?;
        cash_rounding_base_amount_currency = expected_total_amount_currency - total_amount_currency;
        // `rate = abs(total_amount_currency / total_amount) if total_amount else 0.0`
        let rate = if total_amount != 0.0 {
            (total_amount_currency / total_amount).abs()
        } else {
            0.0
        };
        // `cash_rounding_base_amount = company.currency_id.round(crc / rate) if rate else 0.0`
        cash_rounding_base_amount = if rate != 0.0 {
            currency_round(&company_currency, cash_rounding_base_amount_currency / rate).await?
        } else {
            0.0
        };
        if !currency_is_zero(currency, cash_rounding_base_amount_currency).await? {
            if strategy == "add_invoice_line" {
                tax_totals_summary.insert(
                    "cash_rounding_base_amount_currency".to_string(),
                    Value::from(cash_rounding_base_amount_currency),
                );
                tax_totals_summary.insert("cash_rounding_base_amount".to_string(), Value::from(cash_rounding_base_amount));
                add_float(&mut tax_totals_summary, "base_amount_currency", cash_rounding_base_amount_currency)?;
                add_float(&mut tax_totals_summary, "base_amount", cash_rounding_base_amount)?;
                // `subtotals[untaxed_amount_subtotal_label]['base_amount_currency'] += ...`
                // — the summary's copy (Python mutates the shared dict)
                let subtotals_list = subtotals_mut(&mut tax_totals_summary)?;
                for subtotal_value in subtotals_list.iter_mut() {
                    let subtotal = req_object_mut(subtotal_value, "subtotal")?;
                    if subtotal.get("name").and_then(Value::as_str) == Some(UNTAXED_AMOUNT_SUBTOTAL_LABEL) {
                        add_float(subtotal, "base_amount_currency", cash_rounding_base_amount_currency)?;
                        add_float(subtotal, "base_amount", cash_rounding_base_amount)?;
                        break;
                    }
                }
            } else if strategy == "biggest_tax" {
                // `all_subtotal_tax_group = [(subtotal, tax_group) ... if not
                //  currency.is_zero(tax_group['tax_amount_currency'])]` — the
                // port keeps the indexes instead of the dict references.
                let mut all_subtotal_tax_group: Vec<(usize, usize, f64)> = Vec::new();
                for (si, subtotal_value) in subtotals_mut(&mut tax_totals_summary)?.iter().enumerate() {
                    let subtotal = req_object(subtotal_value, "subtotal")?;
                    for (gi, group_value) in req_value(subtotal, "tax_groups")?
                        .as_slice()
                        .map(|items| items.to_vec())
                        .unwrap_or_default()
                        .iter()
                        .enumerate()
                    {
                        let tax_group = req_object(group_value, "tax_group")?;
                        let tax_amount_currency = req_f64(tax_group, "tax_amount_currency")?;
                        if !currency_is_zero(currency, tax_amount_currency).await? {
                            all_subtotal_tax_group.push((si, gi, tax_amount_currency));
                        }
                    }
                }

                // Python `max(..., key=...)` keeps the first maximum
                let mut max: Option<(usize, usize, f64)> = None;
                for item in &all_subtotal_tax_group {
                    max = match max {
                        None => Some(*item),
                        Some(best) if item.2 > best.2 => Some(*item),
                        Some(best) => Some(best),
                    };
                }
                if let Some((max_si, max_gi, _)) = max {
                    let amount_currency = cash_rounding_base_amount_currency;
                    let amount = cash_rounding_base_amount;
                    {
                        let tax_group = tax_group_at_mut(&mut tax_totals_summary, max_si, max_gi)?;
                        add_float(tax_group, "tax_amount_currency", amount_currency)?;
                        add_float(tax_group, "tax_amount", amount)?;
                    }
                    {
                        let subtotal = subtotal_at_mut(&mut tax_totals_summary, max_si)?;
                        add_float(subtotal, "tax_amount_currency", amount_currency)?;
                        add_float(subtotal, "tax_amount", amount)?;
                    }
                    add_float(&mut tax_totals_summary, "tax_amount_currency", amount_currency)?;
                    add_float(&mut tax_totals_summary, "tax_amount", amount)?;
                    tax_totals_summary.insert("has_biggest_tax_cash_rounding".to_string(), Value::Bool(true));
                } else {
                    // Failed to apply the cash rounding since there is no
                    // tax. (Python also resets its two locals here; the port
                    // re-reads them from the summary right after, which gives
                    // 0.0 — the key was never set on this path.)
                }
            }
        }
    }

    // Subtract the cash rounding from the untaxed amounts.
    // `tax_totals_summary.get('cash_rounding_base_amount_currency', 0.0)`
    cash_rounding_base_amount_currency = tax_totals_summary
        .get("cash_rounding_base_amount_currency")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    cash_rounding_base_amount = tax_totals_summary
        .get("cash_rounding_base_amount")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    add_float(&mut tax_totals_summary, "base_amount_currency", -cash_rounding_base_amount_currency)?;
    add_float(&mut tax_totals_summary, "base_amount", -cash_rounding_base_amount)?;
    {
        let subtotals_list = subtotals_mut(&mut tax_totals_summary)?;
        for subtotal_value in subtotals_list.iter_mut() {
            let subtotal = req_object_mut(subtotal_value, "subtotal")?;
            add_float(subtotal, "base_amount_currency", -cash_rounding_base_amount_currency)?;
            add_float(subtotal, "base_amount", -cash_rounding_base_amount)?;
        }
    }
    {
        let base_amount_currency = req_f64(&tax_totals_summary, "base_amount_currency")?;
        encountered_base_amounts.insert(float_repr(base_amount_currency, decimal_places)?);
    }
    tax_totals_summary.insert(
        "same_tax_base".to_string(),
        Value::from(encountered_base_amounts.len() == 1),
    );

    // Non deductible lines (this part is not implemented in the JS-part of
    // the tax total summary computation)
    let taxed_non_deductible_lines: Vec<Object> = base_lines
        .iter()
        .filter(|base_line| {
            base_line
                .get("special_type")
                .map(|value| value == &v!("non_deductible"))
                .unwrap_or(false)
                && base_line.get("tax_ids").map(Value::is_truthy).unwrap_or(false)
        })
        .cloned()
        .collect();
    if !taxed_non_deductible_lines.is_empty() {
        let pairs = aggregate_base_lines_tax_details(recs, &taxed_non_deductible_lines, Grouping::TaxGroup).await?;
        let values_per_grouping_key = aggregate_base_lines_aggregated_values(&pairs)?;
        let subtotal_count = subtotals_mut(&mut tax_totals_summary)?.len();
        for si in 0..subtotal_count {
            let group_count = {
                let subtotal = subtotal_at(&tax_totals_summary, si)?;
                req_value(subtotal, "tax_groups")?
                    .as_slice()
                    .map(|items| items.len())
                    .unwrap_or(0)
            };
            for gi in 0..group_count {
                // `values_per_grouping_key[self.env['account.tax.group'].browse(tax_group['id'])]`
                let group_id = {
                    let tax_group = tax_group_at(&tax_totals_summary, si, gi)?;
                    m2o_id_of(req_value(tax_group, "id")?)?
                };
                let key = super::dumps_sorted_ascii(&group_id);
                let tax_values = values_per_grouping_key
                    .get(&key)
                    .ok_or_else(|| OdooError::internal(format!("KeyError: {key}")))?;
                let tax_amount = req_f64(&tax_values.values, "tax_amount")?;
                let tax_amount_currency = req_f64(&tax_values.values, "tax_amount_currency")?;
                let base_amount = req_f64(&tax_values.values, "base_amount")?;
                let base_amount_currency = req_f64(&tax_values.values, "base_amount_currency")?;

                {
                    let tax_group = tax_group_at_mut(&mut tax_totals_summary, si, gi)?;
                    tax_group.insert("non_deductible_tax_amount".to_string(), Value::from(tax_amount));
                    tax_group.insert("non_deductible_tax_amount_currency".to_string(), Value::from(tax_amount_currency));
                    add_float(tax_group, "tax_amount", -tax_amount)?;
                    add_float(tax_group, "tax_amount_currency", -tax_amount_currency)?;
                    add_float(tax_group, "base_amount", -base_amount)?;
                    add_float(tax_group, "base_amount_currency", -base_amount_currency)?;
                }
                {
                    let subtotal = subtotal_at_mut(&mut tax_totals_summary, si)?;
                    add_float(subtotal, "tax_amount", -tax_amount)?;
                    add_float(subtotal, "tax_amount_currency", -tax_amount_currency)?;
                }
                add_float(&mut tax_totals_summary, "tax_amount", -tax_amount)?;
                add_float(&mut tax_totals_summary, "tax_amount_currency", -tax_amount_currency)?;
            }
        }
    }

    // Total amount.
    let total_amount_currency =
        req_f64(&tax_totals_summary, "base_amount_currency")? + req_f64(&tax_totals_summary, "tax_amount_currency")?
            + cash_rounding_base_amount_currency;
    let total_amount = req_f64(&tax_totals_summary, "base_amount")?
        + req_f64(&tax_totals_summary, "tax_amount")?
        + cash_rounding_base_amount;
    tax_totals_summary.insert("total_amount_currency".to_string(), Value::from(total_amount_currency));
    tax_totals_summary.insert("total_amount".to_string(), Value::from(total_amount));

    Ok(tax_totals_summary)
}

/// `tax_totals_summary['subtotals'][si]`.
fn subtotal_at<'a>(summary: &'a Object, si: usize) -> OdooResult<&'a Object> {
    let subtotals = summary
        .get("subtotals")
        .and_then(Value::as_slice)
        .ok_or_else(|| OdooError::internal("KeyError: tax_totals_summary['subtotals']"))?;
    req_object(
        subtotals
            .get(si)
            .ok_or_else(|| OdooError::internal(format!("IndexError: subtotals[{si}]")))?,
        "subtotal",
    )
}

/// The mutable counterpart of [`subtotal_at`].
fn subtotal_at_mut<'a>(summary: &'a mut Object, si: usize) -> OdooResult<&'a mut Object> {
    let subtotals = summary
        .get_mut("subtotals")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| OdooError::internal("KeyError: tax_totals_summary['subtotals']"))?;
    req_object_mut(
        subtotals
            .get_mut(si)
            .ok_or_else(|| OdooError::internal(format!("IndexError: subtotals[{si}]")))?,
        "subtotal",
    )
}

/// `tax_totals_summary['subtotals'][si]['tax_groups']` as a list.
fn subtotal_tax_groups<'a>(summary: &'a Object, si: usize) -> OdooResult<&'a [Value]> {
    req_value(subtotal_at(summary, si)?, "tax_groups")?
        .as_slice()
        .ok_or_else(|| OdooError::internal("KeyError: subtotal['tax_groups']"))
}

/// `tax_totals_summary['subtotals'][si]['tax_groups'][gi]`.
fn tax_group_at<'a>(summary: &'a Object, si: usize, gi: usize) -> OdooResult<&'a Object> {
    let groups = subtotal_tax_groups(summary, si)?;
    req_object(
        groups
            .get(gi)
            .ok_or_else(|| OdooError::internal(format!("IndexError: tax_groups[{gi}]")))?,
        "tax_group",
    )
}

/// The mutable counterpart of [`tax_group_at`].
fn tax_group_at_mut<'a>(summary: &'a mut Object, si: usize, gi: usize) -> OdooResult<&'a mut Object> {
    let subtotal = subtotal_at_mut(summary, si)?;
    let groups = subtotal
        .get_mut("tax_groups")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| OdooError::internal("KeyError: subtotal['tax_groups']"))?;
    req_object_mut(
        groups
            .get_mut(gi)
            .ok_or_else(|| OdooError::internal(format!("IndexError: tax_groups[{gi}]")))?,
        "tax_group",
    )
}

