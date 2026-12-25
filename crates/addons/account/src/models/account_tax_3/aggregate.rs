//! The aggregator of tax details of `account.tax`
//! (`odoo/addons/account/models/account_tax.py` lines 2559-2758):
//! `_aggregate_base_line_tax_details`, `_aggregate_base_lines_tax_details`
//! and `_aggregate_base_lines_aggregated_values`.
//!
//! Python groups the values by dict keys (the `grouping_function` results,
//! `frozendict`ed when dicts); the port keys those maps by the canonical JSON
//! of the key value ([`super::dumps_sorted_ascii`]) and keeps the original
//! value inside the aggregated dict under `grouping_key`, like Python.
//!
//! The Python `grouping_function` arguments are callables, which cannot cross
//! the dynamic-call boundary (contract §13): the registered
//! `_aggregate_base_line_tax_details` / `_aggregate_base_lines_tax_details`
//! keep their signatures and panic on them, while the aggregation logic runs
//! as the local helpers, driven by the [`Grouping`] enum of the five grouping
//! functions the range defines (each one is a local closure of the Python
//! method that uses it).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::{dumps_sorted_ascii, ids_of_value, ids_value, req_f64, req_object, req_value, OrderedMap};

// ---------------------------------------------------------------------------
// The grouping functions of the range (the Python local closures)
// ---------------------------------------------------------------------------

/// The grouping functions of the account-tax ranges (and the ones the sibling
/// units pass): each variant stands for one local `grouping_function` closure
/// of the Python methods.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Grouping {
    /// The one of `_round_tax_details_tax_amounts` (account_tax.py:1960).
    TaxAmounts,
    /// The one of `_round_tax_details_base_lines` (account_tax.py:2071).
    TaxBaseLines,
    /// The one of `_round_tax_details_tax_amounts_from_tax_lines`
    /// (account_tax.py:2174).
    TaxAmountsFromTaxLines,
    /// `global_grouping_function` of `_get_tax_totals_summary`
    /// (account_tax.py:2841) — also the `total_grouping_function` /
    /// `grouping_function_total` of the sibling units (account_move.py:5221,
    /// account_tax.py:3609): `True` for every entry with a truthy tax_data.
    Global,
    /// `tax_group_grouping_function` of `_get_tax_totals_summary`
    /// (account_tax.py:2864).
    TaxGroup,
    /// `tax_details_grouping_function` of `account.move
    /// ._prepare_invoice_aggregated_taxes` without a `grouping_key_generator`
    /// (account_move.py:5243): `None` when the total grouping excludes the
    /// entry, the `tax` of the tax_data otherwise.
    TaxDetails,
    /// `grouping_function_tax` of the target-amount helpers (account_tax.py:3624,
    /// :4465): `str(tax_data['tax'].id)` for a truthy tax_data, `None` otherwise.
    TaxIdStr,
}

/// Run the grouping function: `grouping_function(base_line, tax_data)`,
/// `None` being Python's `None` key (the falsy `tax_data` cases).
pub(super) async fn grouping_key_of(
    grouping: Grouping,
    recs: &Records,
    base_line: &Object,
    tax_data: Option<&Object>,
) -> OdooResult<Option<Value>> {
    match grouping {
        Grouping::TaxAmounts => match tax_data {
            None => Ok(None),
            Some(td) => Ok(Some(v!({
                "tax": req_value(td, "tax")?.clone(),
                "currency": req_value(base_line, "currency_id")?.clone(),
                "is_refund": req_value(base_line, "is_refund")?.clone(),
                "is_reverse_charge": req_value(td, "is_reverse_charge")?.clone(),
                "price_include": req_value(td, "price_include")?.clone(),
                "computation_key": req_value(base_line, "computation_key")?.clone(),
            }))),
        },
        Grouping::TaxBaseLines => Ok(Some(v!({
            "currency": req_value(base_line, "currency_id")?.clone(),
            "is_refund": req_value(base_line, "is_refund")?.clone(),
            "computation_key": req_value(base_line, "computation_key")?.clone(),
        }))),
        Grouping::TaxAmountsFromTaxLines => match tax_data {
            None => Ok(None),
            Some(td) => Ok(Some(v!({
                "tax": req_value(td, "tax")?.clone(),
                "currency": req_value(base_line, "currency_id")?.clone(),
                "is_refund": req_value(base_line, "is_refund")?.clone(),
            }))),
        },
        Grouping::Global => Ok(tax_data.map(|_| Value::Bool(true))),
        Grouping::TaxGroup => match tax_data {
            None => Ok(None),
            Some(td) => {
                let tax = recs.model("account.tax").browse(ids_of_value(req_value(td, "tax")?));
                let group = tax.recs("tax_group_id").await?;
                Ok(Some(ids_value(&group)))
            }
        },
        Grouping::TaxDetails => match tax_data {
            None => Ok(None),
            Some(td) => Ok(Some(req_value(td, "tax")?.clone())),
        },
        Grouping::TaxIdStr => match tax_data {
            None => Ok(None),
            Some(td) => Ok(Some(Value::from(tax_id_str(req_value(td, "tax")?)))),
        },
    }
}

/// `str(tax.id)` — the string key Python builds for the manual tax amounts
/// and the tax-amount propagation maps.
fn tax_id_str(value: &Value) -> String {
    match value {
        Value::Int(id) => id.to_string(),
        _ => value.to_string(),
    }
}

/// The recordset value `tax_data['taxes']` (or any tax ids value) as the
/// per-tax items Python iterates (`for tax in tax_data['taxes']`).
fn ids_items(value: &Value) -> Vec<Value> {
    match value {
        Value::Int(_) => vec![value.clone()],
        items @ (Value::Array(_) | Value::Tuple(_)) => items.as_slice().map(|items| items.to_vec()).unwrap_or_default(),
        _ => vec![],
    }
}

// ---------------------------------------------------------------------------
// The native shapes (the maps the port keeps while aggregating)
// ---------------------------------------------------------------------------

/// One entry of the per-base-line aggregation (`_aggregate_base_line_tax_details`):
/// the grouping key value, the values dict (Python's `values`, `taxes_data`
/// included) and the indexes of the aggregated tax_data entries inside
/// `base_line['tax_details']['taxes_data']` (the port's stand-in for Python's
/// dict aliasing, needed to write the distributed amounts back).
#[derive(Debug)]
pub(crate) struct LineAggEntry {
    /// The grouping key value; `None` is Python's `None` key.
    pub key: Option<Value>,
    /// The values dict (Python's `values`).
    pub values: Object,
    /// The indexes of `values['taxes_data']` entries inside
    /// `base_line['tax_details']['taxes_data']`, in the same order.
    pub tax_indexes: Vec<usize>,
}

/// `<canonical JSON of the grouping key, entry>`, insertion-ordered like the
/// Python dict.
pub(crate) type LineAggMap = OrderedMap<LineAggEntry>;

/// One entry of the document-level aggregation
/// (`_aggregate_base_lines_aggregated_values`): the values dict
/// (`base_line_x_taxes_data` included) and, for each pair of it, the index of
/// the base line in the aggregated list and the indexes of the tax_data
/// entries inside `base_line['tax_details']['taxes_data']`.
#[derive(Debug)]
pub(crate) struct DocAggEntry {
    pub key: Option<Value>,
    pub values: Object,
    pub tax_paths: Vec<(usize, Vec<usize>)>,
}

/// `<canonical JSON of the grouping key, entry>`, insertion-ordered like the
/// Python dict.
pub(crate) type DocAggMap = OrderedMap<DocAggEntry>;

/// The 18 float fields the document-level aggregation initializes to `0.0`
/// (Python's `default_float_fields` set; the port keeps a deterministic
/// order, Python iterates a set).
pub(super) fn default_float_fields() -> Vec<String> {
    let mut fields = Vec::with_capacity(18);
    for prefix in ["", "raw_", "target_"] {
        for suffix in ["_currency", ""] {
            for field in ["base_amount", "tax_amount", "total_excluded"] {
                fields.push(format!("{prefix}{field}{suffix}"));
            }
        }
    }
    fields
}

// ---------------------------------------------------------------------------
// `_aggregate_base_line_tax_details` (account_tax.py:2560)
// ---------------------------------------------------------------------------

/// The body of `_aggregate_base_line_tax_details`: aggregate the tax details
/// for a single line according the grouping function passed as parameter.
pub(crate) async fn aggregate_base_line_tax_details(
    recs: &Records,
    base_line: &Object,
    grouping: Grouping,
) -> OdooResult<LineAggMap> {
    let tax_details = req_object(
        req_value(base_line, "tax_details")?,
        "base_line['tax_details']",
    )?;
    let taxes_data = req_value(tax_details, "taxes_data")?
        .as_slice()
        .map(|items| items.to_vec())
        .unwrap_or_default();
    let manual_tax_amounts = req_value(base_line, "manual_tax_amounts")?.clone();
    let manual_tax_amounts = manual_tax_amounts.as_object().filter(|_| manual_tax_amounts.is_truthy());
    // `defaultdict(lambda: defaultdict(float))`
    let mut tax_amount_to_propagate: super::OrderedMap<super::OrderedMap<f64>> = super::OrderedMap::new();

    let mut values_per_grouping_key = LineAggMap::new();
    // `for tax_data in (taxes_data or [None])` — the None marker carries no
    // index into `taxes_data`
    let iter: Vec<Option<(usize, Object)>> = if taxes_data.is_empty() {
        vec![None]
    } else {
        let mut iter = Vec::with_capacity(taxes_data.len());
        for (index, item) in taxes_data.iter().enumerate() {
            iter.push(Some((index, req_object(item, "tax_details['taxes_data'] entry")?.clone())));
        }
        iter
    };
    for tax_data in iter {
        let (tax_index, tax_data) = match tax_data {
            Some((index, tax_data)) => (Some(index), Some(tax_data)),
            None => (None, None),
        };
        // `manual_tax_amounts and tax_data and manual_tax_amounts.get(str(tax_data['tax'].id)) or {}`
        let current_manual_tax_amounts: Object = match (manual_tax_amounts, &tax_data) {
            (Some(manual), Some(td)) => {
                let tax_id_str = tax_id_str(req_value(td, "tax")?);
                manual.get(&tax_id_str).and_then(Value::as_object).cloned().unwrap_or_default()
            }
            _ => Object::new(),
        };
        let grouping_key = grouping_key_of(grouping, recs, base_line, tax_data.as_ref()).await?;
        let key_json = match &grouping_key {
            None => "null".to_string(),
            Some(value) => dumps_sorted_ascii(value),
        };

        // Base amount.
        let entry = values_per_grouping_key.entry_or_insert_with(&key_json, || LineAggEntry {
            key: grouping_key.clone(),
            values: Object::new(),
            tax_indexes: Vec::new(),
        });
        {
            let values = &mut entry.values;
            values.insert("grouping_key".to_string(), grouping_key.clone().unwrap_or(Value::Null));
            values.insert("taxes_data".to_string(), Value::Array(Vec::new()));
            for suffix in ["_currency", ""] {
                let excluded_rounded_field = format!("total_excluded{suffix}");
                let excluded_delta_field = format!("delta_{excluded_rounded_field}");
                let excluded_raw_field = format!("raw_{excluded_rounded_field}");
                let excluded_target_field = format!("target_{excluded_rounded_field}");
                let excluded_manual_field = format!("manual_{excluded_rounded_field}");
                let mut excluded_rounded_amount =
                    req_f64(tax_details, &excluded_rounded_field)? + req_f64(tax_details, &excluded_delta_field)?;
                let mut excluded_raw_amount = req_f64(tax_details, &excluded_raw_field)?;
                if let Some(td) = &tax_data {
                    let tax_key = tax_id_str(req_value(td, "tax")?);
                    if let Some(propagated) = tax_amount_to_propagate.get(&tax_key) {
                        if let Some(amount) = propagated.get(excluded_rounded_field.as_str()) {
                            excluded_rounded_amount += amount;
                        }
                        if let Some(amount) = propagated.get(excluded_raw_field.as_str()) {
                            excluded_raw_amount += amount;
                        }
                    }
                }
                values.insert(excluded_rounded_field.clone(), Value::from(excluded_rounded_amount));
                values.insert(excluded_raw_field.clone(), Value::from(excluded_raw_amount));
                let excluded_target_amount = if !req_value(base_line, &excluded_manual_field)?.is_null() {
                    req_value(base_line, &excluded_manual_field)?.clone()
                } else if suffix.is_empty() && !req_value(base_line, "manual_total_excluded_currency")?.is_null() {
                    Value::from(excluded_rounded_amount)
                } else {
                    Value::from(excluded_raw_amount)
                };
                values.insert(excluded_target_field, excluded_target_amount.clone());

                let tax_base_rounded_field = format!("base_amount{suffix}");
                let tax_base_raw_field = format!("raw_{tax_base_rounded_field}");
                let tax_base_target_field = format!("target_{tax_base_rounded_field}");
                if let Some(td) = &tax_data {
                    values.insert(tax_base_rounded_field.clone(), req_value(td, &tax_base_rounded_field)?.clone());
                    values.insert(tax_base_raw_field.clone(), req_value(td, &tax_base_raw_field)?.clone());
                    if current_manual_tax_amounts.contains_key(&tax_base_rounded_field) {
                        values.insert(
                            tax_base_target_field,
                            current_manual_tax_amounts
                                .get(&tax_base_rounded_field)
                                .cloned()
                                .unwrap_or(Value::Bool(false)),
                        );
                    } else if suffix.is_empty() && current_manual_tax_amounts.contains_key("base_amount_currency") {
                        values.insert(tax_base_target_field, req_value(td, &tax_base_rounded_field)?.clone());
                    } else {
                        values.insert(tax_base_target_field, req_value(td, &tax_base_raw_field)?.clone());
                    }
                } else {
                    values.insert(tax_base_rounded_field.clone(), Value::from(excluded_rounded_amount));
                    values.insert(tax_base_raw_field.clone(), Value::from(excluded_raw_amount));
                    values.insert(tax_base_target_field, excluded_target_amount.clone());
                }

                let tax_rounded_field = format!("tax_amount{suffix}");
                let tax_raw_field = format!("raw_{tax_rounded_field}");
                let tax_target_field = format!("target_{tax_rounded_field}");
                values.insert(tax_rounded_field.clone(), Value::from(0.0));
                values.insert(tax_raw_field.clone(), Value::from(0.0));
                values.insert(tax_target_field.clone(), Value::from(0.0));
            }
        }

        // Tax amount.
        if let Some(td) = &tax_data {
            // Compute the amount that should be propagated by tax
            let raw_tax_amount = req_f64(td, "raw_tax_amount")?;
            let raw_tax_amount_currency = req_f64(td, "raw_tax_amount_currency")?;
            let tax_amount = req_f64(td, "tax_amount")?;
            let tax_amount_currency = req_f64(td, "tax_amount_currency")?;
            for tax in ids_items(req_value(td, "taxes")?) {
                let propagated =
                    tax_amount_to_propagate.entry_or_insert_with(tax_id_str(&tax), super::OrderedMap::new);
                *propagated.entry_or_insert("raw_total_excluded", 0.0) += raw_tax_amount;
                *propagated.entry_or_insert("raw_total_excluded_currency", 0.0) += raw_tax_amount_currency;
                *propagated.entry_or_insert("total_excluded", 0.0) += tax_amount;
                *propagated.entry_or_insert("total_excluded_currency", 0.0) += tax_amount_currency;
            }

            let reverse_charge_sign = if req_value(td, "is_reverse_charge")?.is_truthy() {
                -1.0
            } else {
                1.0
            };
            let values = &mut values_per_grouping_key
                .get_mut(&key_json)
                .ok_or_else(|| OdooError::internal("KeyError: values_per_grouping_key[grouping_key]"))?
                .values;
            let mut taxes_data_values = values
                .get("taxes_data")
                .and_then(Value::as_slice)
                .map(|items| items.to_vec())
                .unwrap_or_default();
            for suffix in ["_currency", ""] {
                let tax_rounded_field = format!("tax_amount{suffix}");
                let tax_raw_field = format!("raw_{tax_rounded_field}");
                let tax_target_field = format!("target_{tax_rounded_field}");
                let rounded_amount = req_f64(values, &tax_rounded_field)? + req_f64(td, &tax_rounded_field)?;
                values.insert(tax_rounded_field.clone(), Value::from(rounded_amount));
                let raw_amount = req_f64(values, &tax_raw_field)? + req_f64(td, &tax_raw_field)?;
                values.insert(tax_raw_field.clone(), Value::from(raw_amount));
                if current_manual_tax_amounts.contains_key(&tax_rounded_field) {
                    let manual = req_f64(&current_manual_tax_amounts, &tax_rounded_field)?;
                    let target_amount = req_f64(values, &tax_target_field)? + reverse_charge_sign * manual;
                    values.insert(tax_target_field.clone(), Value::from(target_amount));
                } else if suffix.is_empty() && current_manual_tax_amounts.contains_key("tax_amount_currency") {
                    // Python assigns here (`=`, not `+=`)
                    values.insert(tax_target_field.clone(), req_value(td, &tax_rounded_field)?.clone());
                } else {
                    let target_amount = req_f64(values, &tax_target_field)? + req_f64(td, &tax_raw_field)?;
                    values.insert(tax_target_field.clone(), Value::from(target_amount));
                }
            }
            taxes_data_values.push(Value::Object(td.clone()));
            values.insert("taxes_data".to_string(), Value::from_vec(taxes_data_values));
            let entry = values_per_grouping_key
                .get_mut(&key_json)
                .ok_or_else(|| OdooError::internal("KeyError: values_per_grouping_key[grouping_key]"))?;
            entry.tax_indexes.push(tax_index.expect("a tax_data entry always carries its index"));
        }
    }

    Ok(values_per_grouping_key)
}

method! {
    /// `_aggregate_base_line_tax_details(self, base_line, grouping_function)`
    /// — `@api.model` (account_tax.py:2560). Mirror of the same method in
    /// account_tax.js. PLZ KEEP BOTH METHODS CONSISTENT WITH EACH OTHERS.
    ///
    /// The `grouping_function` argument is a callable, which has no `Value`
    /// representation (contract §13); the aggregation logic runs as the local
    /// helper [`aggregate_base_line_tax_details`], driven by the [`Grouping`]
    /// enum of the five grouping functions of the range.
    pub async fn _aggregate_base_line_tax_details(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _base_line: Value = p.get("base_line", Value::Bool(false))?;
        let _grouping_function: Value = p.get("grouping_function", Value::Bool(false))?;
        p.done()?;
        let _ = recs;
        todo!(
            "TODO(port): account_tax.py:2560 the grouping_function callable has no Value \
             representation (contract §13); the logic runs as the local helper \
             aggregate_base_line_tax_details (Grouping enum)"
        )
    }
}

// ---------------------------------------------------------------------------
// `_aggregate_base_lines_tax_details` (account_tax.py:2697)
// ---------------------------------------------------------------------------

/// The body of `_aggregate_base_lines_tax_details`: call
/// `_aggregate_base_line_tax_details` on multiple base lines at once, keeping
/// the base line of each result (Python's list of tuples).
pub(crate) async fn aggregate_base_lines_tax_details(
    recs: &Records,
    base_lines: &[Object],
    grouping: Grouping,
) -> OdooResult<Vec<(Value, LineAggMap)>> {
    let mut pairs = Vec::with_capacity(base_lines.len());
    for base_line in base_lines {
        let aggregated = aggregate_base_line_tax_details(recs, base_line, grouping).await?;
        pairs.push((Value::Object(base_line.clone()), aggregated));
    }
    Ok(pairs)
}

/// The wire shape the dynamic-call consumers of
/// `_aggregate_base_lines_tax_details` parse: a list of
/// `[base_line, {grouping_key_json: values}]` pairs, the values dict without
/// the internal bookkeeping (Python returns the plain `values` dicts).
pub(crate) fn pairs_to_value(pairs: &[(Value, LineAggMap)]) -> Value {
    let mut items = Vec::with_capacity(pairs.len());
    for (base_line, aggregated) in pairs {
        let mut values_map = Object::new();
        for (json_key, entry) in aggregated.iter() {
            values_map.insert(json_key.clone(), Value::Object(entry.values.clone()));
        }
        items.push(Value::Tuple(vec![base_line.clone(), Value::Object(values_map)]));
    }
    Value::from_vec(items)
}

method! {
    /// `_aggregate_base_lines_tax_details(self, base_lines,
    /// grouping_function)` — `@api.model` (account_tax.py:2697). Mirror of
    /// the same method in account_tax.js. PLZ KEEP BOTH METHODS CONSISTENT
    /// WITH EACH OTHERS.
    ///
    /// The `grouping_function` argument is a callable, which has no `Value`
    /// representation (contract §13); see `_aggregate_base_line_tax_details`.
    pub async fn _aggregate_base_lines_tax_details(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _base_lines: Value = p.get("base_lines", Value::Bool(false))?;
        let _grouping_function: Value = p.get("grouping_function", Value::Bool(false))?;
        p.done()?;
        let _ = recs;
        todo!(
            "TODO(port): account_tax.py:2697 the grouping_function callable has no Value \
             representation (contract §13); the logic runs as the local helper \
             aggregate_base_lines_tax_details (Grouping enum)"
        )
    }
}

// ---------------------------------------------------------------------------
// `_aggregate_base_lines_aggregated_values` (account_tax.py:2714)
// ---------------------------------------------------------------------------

/// The body of `_aggregate_base_lines_aggregated_values`: aggregate the
/// values returned by `_aggregate_base_lines_tax_details` for the whole
/// document.
pub(crate) fn aggregate_base_lines_aggregated_values(pairs: &[(Value, LineAggMap)]) -> OdooResult<DocAggMap> {
    let default_float_fields = default_float_fields();
    let mut values_per_grouping_key = DocAggMap::new();
    for (base_line_index, (base_line, aggregated_values)) in pairs.iter().enumerate() {
        for (grouping_key, entry) in aggregated_values.iter() {
            let agg_values = values_per_grouping_key.entry_or_insert_with(grouping_key, || {
                let mut values = Object::new();
                for field in &default_float_fields {
                    values.insert(field.clone(), Value::from(0.0));
                }
                values.insert("base_line_x_taxes_data".to_string(), Value::Array(Vec::new()));
                DocAggEntry {
                    key: entry.key.clone(),
                    values,
                    tax_paths: Vec::new(),
                }
            });
            for field in &default_float_fields {
                let current = req_f64(&agg_values.values, field)?;
                let increment = req_f64(&entry.values, field)?;
                agg_values.values.insert(field.clone(), Value::from(current + increment));
            }
            agg_values.values.insert("grouping_key".to_string(), entry.key.clone().unwrap_or(Value::Null));
            agg_values.tax_paths.push((base_line_index, entry.tax_indexes.clone()));
            // `agg_values['base_line_x_taxes_data'].append((base_line, values['taxes_data']))`
            let pairs_value = req_value(&agg_values.values, "base_line_x_taxes_data")?
                .as_slice()
                .map(|items| items.to_vec())
                .unwrap_or_default();
            let mut pairs_value = pairs_value;
            pairs_value.push(Value::Tuple(vec![
                base_line.clone(),
                req_value(&entry.values, "taxes_data")?.clone(),
            ]));
            agg_values.values.insert("base_line_x_taxes_data".to_string(), Value::from_vec(pairs_value));
        }
    }
    Ok(values_per_grouping_key)
}

/// The per-line aggregation map of a dynamic-call payload: a dict whose keys
/// are the canonical JSON of the grouping keys and whose values carry
/// `grouping_key` (the key value) and the aggregated fields.
fn line_agg_map_of_value(value: &Value) -> OdooResult<LineAggMap> {
    let object = req_object(value, "aggregated_values")?;
    let mut map = LineAggMap::new();
    for (json_key, values_value) in object {
        let values = req_object(values_value, "aggregated_values entry")?.clone();
        let key = match values.get("grouping_key") {
            Some(key) if !key.is_null() => Some(key.clone()),
            _ => None,
        };
        map.insert(
            json_key.clone(),
            LineAggEntry {
                key,
                values,
                tax_indexes: Vec::new(),
            },
        );
    }
    Ok(map)
}

method! {
    /// `_aggregate_base_lines_aggregated_values(self,
    /// base_lines_aggregated_values)` — `@api.model` (account_tax.py:2714).
    /// Mirror of the same method in account_tax.js. PLZ KEEP BOTH METHODS
    /// CONSISTENT WITH EACH OTHERS.
    ///
    /// Python returns a dict keyed by the grouping-key values; a dynamic call
    /// cannot carry non-string keys, so the port keys the result by the
    /// canonical JSON of each key and keeps the key value inside the values
    /// dict (`grouping_key`), like the port's other dict-keyed results.
    pub async fn _aggregate_base_lines_aggregated_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let base_lines_aggregated_values: Value = p.get("base_lines_aggregated_values", Value::Bool(false))?;
        p.done()?;
        let _ = recs;
        // a list of `[base_line, {grouping_key_json: values}]` pairs
        let items = base_lines_aggregated_values
            .as_slice()
            .map(|items| items.to_vec())
            .unwrap_or_default();
        let mut pairs = Vec::with_capacity(items.len());
        for item in items {
            let base_line = item.idx(0).cloned().unwrap_or(Value::Bool(false));
            let aggregated_values = item.idx(1).cloned().unwrap_or(Value::Bool(false));
            pairs.push((base_line, line_agg_map_of_value(&aggregated_values)?));
        }
        let values_per_grouping_key = aggregate_base_lines_aggregated_values(&pairs)?;
        let mut result = Object::new();
        for (grouping_key, entry) in values_per_grouping_key.iter() {
            result.insert(grouping_key.clone(), Value::Object(entry.values.clone()));
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}
