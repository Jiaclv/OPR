//! The generic-representation helpers of `account_tax.py` (lines 1398-1549):
//! `_export_base_line_extra_tax_data`, `_import_base_line_extra_tax_data`,
//! `_reverse_quantity_base_line_extra_tax_data` and
//! `_turn_base_line_is_refund_flag_off`.
//!
//! The base lines are plain dicts in Python; the port passes them as `Value`
//! objects. The recordset entries of a base line (`tax_ids`,
//! `currency_id`) travel as ids, the dynamic-call convention of the port
//! (contract §14) — the Python reads `.id` on them anyway.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

method! {
    /// `_export_base_line_extra_tax_data(base_line)` — `@api.model`
    /// (account_tax.py:1398): export the extra values about the taxes engine
    /// into the extra_tax_data json field.
    pub async fn _export_base_line_extra_tax_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        let mut p = Params::new(args, kwargs);
        let base_line: Value = p.get("base_line", Value::Null)?;
        p.done()?;
        let base_line = base_line
            .as_object()
            .ok_or_else(|| OdooError::internal("base_line must be a dict"))?;
        let mut results = Object::new();
        if field(&base_line, "computation_key")?.is_truthy() {
            results.insert("computation_key".to_string(), field(&base_line, "computation_key")?.clone());
        }

        let mut store_source_data = false;
        // `is not None` — only the explicit absence is skipped
        if !field(&base_line, "manual_total_excluded_currency")?.is_null() {
            results.insert(
                "manual_total_excluded_currency".to_string(),
                field(&base_line, "manual_total_excluded_currency")?.clone(),
            );
            store_source_data = true;
        }
        if !field(&base_line, "manual_total_excluded")?.is_null() {
            results.insert("manual_total_excluded".to_string(), field(&base_line, "manual_total_excluded")?.clone());
            store_source_data = true;
        }
        if field(&base_line, "manual_tax_amounts")?.is_truthy() {
            results.insert("manual_tax_amounts".to_string(), field(&base_line, "manual_tax_amounts")?.clone());
            store_source_data = true;
        }

        if store_source_data {
            // `base_line['currency_id'].id`: the port carries the currency as
            // its id already
            results.insert("currency_id".to_string(), field(&base_line, "currency_id")?.clone());
            results.insert("price_unit".to_string(), field(&base_line, "price_unit")?.clone());
            results.insert("discount".to_string(), field(&base_line, "discount")?.clone());
            results.insert("quantity".to_string(), field(&base_line, "quantity")?.clone());
            results.insert("rate".to_string(), field(&base_line, "rate")?.clone());
        }
        Ok(Ret::Value(Value::Object(results)))
    }
}

/// `base_line['name']` with the Python `KeyError` on a missing key.
fn field<'a>(base_line: &'a Object, name: &str) -> OdooResult<&'a Value> {
    base_line
        .get(name)
        .ok_or_else(|| OdooError::internal(format!("KeyError: {name:?}")))
}

method! {
    /// `_import_base_line_extra_tax_data(base_line, extra_tax_data)` —
    /// `@api.model` (account_tax.py:1433): import the 'extra_tax_data' json
    /// value into the base line passed as parameter.
    pub async fn _import_base_line_extra_tax_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let base_line: Value = p.get("base_line", Value::Null)?;
        let extra_tax_data: Option<Value> = p.opt("extra_tax_data")?;
        p.done()?;
        let base_line = base_line
            .as_object()
            .ok_or_else(|| OdooError::internal("base_line must be a dict"))?;
        let mut results = Object::new();
        if let Some(extra_tax_data) = extra_tax_data.as_ref().filter(|data| data.is_truthy()) {
            let extra_tax_data = extra_tax_data
                .as_object()
                .ok_or_else(|| OdooError::internal("extra_tax_data must be a dict"))?;
            if extra_tax_data.get("computation_key").map(Value::is_truthy).unwrap_or(false) {
                results.insert(
                    "computation_key".to_string(),
                    extra_tax_data.get("computation_key").cloned().unwrap_or(Value::Null),
                );
            }
        }

        // manual_tax_amounts = extra_tax_data.get('manual_tax_amounts') or {} if extra_tax_data else None
        let manual_tax_amounts: Option<Value> = extra_tax_data.as_ref().map(|data| {
            data.get("manual_tax_amounts")
                .cloned()
                .filter(Value::is_truthy)
                .unwrap_or_else(|| Value::Object(Object::new()))
        });
        let extra_tax_data_tax_ids: Vec<String> = manual_tax_amounts
            .as_ref()
            .and_then(Value::as_object)
            .map(|amounts| amounts.keys().cloned().collect())
            .unwrap_or_default();
        // sorted_taxes = base_line['tax_ids']._flatten_taxes_and_sort_them()[0]
        let tax_ids = recs
            .model("account.tax")
            .browse(super::ids_of_value(field(&base_line, "tax_ids")?));
        let sorted_taxes = super::tax_computation::flatten_taxes_and_sort_them(&tax_ids).await?.0;

        let currency_id = field(&base_line, "currency_id")?.clone();
        let extra_tax_data = match extra_tax_data.as_ref().filter(|data| data.is_truthy()) {
            Some(data) => data.as_object().ok_or_else(|| OdooError::internal("extra_tax_data must be a dict"))?,
            None => {
                return Ok(Ret::Value(Value::Object(results)));
            }
        };
        let extra_currency_id = extra_tax_data.get("currency_id").cloned().unwrap_or(Value::Bool(false));
        let same_currency = currency_id.is_truthy() && currency_id.py_eq(&extra_currency_id);
        if same_currency {
            let currency = recs.model("res.currency").browse(super::ids_of_value(&currency_id));
            // `base_line['currency_id'].compare_amounts(base_line[f], extra_tax_data[f]) == 0`
            let compare_amounts = |currency: &Records, base_line: &Object, field_name: &str, other: Option<&Value>| {
                let field_value = field(base_line, field_name).cloned();
                let other = other.cloned().unwrap_or(Value::Null);
                let currency = currency.clone();
                async move {
                    let field_value: Value = field_value?;
                    let compare = super::call_value(
                        currency.call("compare_amounts", &[field_value, other], &Object::new()).await?,
                    );
                    Ok::<bool, OdooError>(compare.as_i64() == Some(0))
                }
            };
            if compare_amounts(&currency, &base_line, "price_unit", extra_tax_data.get("price_unit")).await?
                && compare_amounts(&currency, &base_line, "discount", extra_tax_data.get("discount")).await?
                && compare_amounts(&currency, &base_line, "quantity", extra_tax_data.get("quantity")).await?
                && sorted_taxes.len() == extra_tax_data_tax_ids.len()
                && sorted_taxes.iter().all(|tax| {
                    let id = match tax.id() {
                        Ok(Id::Db(id)) => id.to_string(),
                        Ok(Id::New(new_id)) => new_id.py_str(),
                        Err(_) => String::new(),
                    };
                    extra_tax_data_tax_ids.iter().any(|key| *key == id)
                })
            {
                results.insert(
                    "price_unit".to_string(),
                    extra_tax_data.get("price_unit").cloned().unwrap_or(Value::Null),
                );

                // if base_line['rate'] and extra_tax_data.get('rate'): delta_rate = base_line['rate'] / extra_tax_data['rate']
                let rate_value = field(&base_line, "rate")?;
                let extra_rate_value = extra_tax_data.get("rate");
                let delta_rate = if rate_value.is_truthy() && extra_rate_value.map(Value::is_truthy).unwrap_or(false) {
                    rate_value.to_f64().unwrap_or(0.0) / extra_rate_value.and_then(Value::as_f64).unwrap_or(1.0)
                } else {
                    1.0
                };

                if let Some(value) = extra_tax_data.get("manual_total_excluded_currency") {
                    results.insert("manual_total_excluded_currency".to_string(), value.clone());
                }
                if let Some(value) = extra_tax_data.get("manual_total_excluded") {
                    results.insert(
                        "manual_total_excluded".to_string(),
                        Value::from(value.to_f64().unwrap_or(0.0) / delta_rate),
                    );
                }

                if let Some(manual_tax_amounts) = manual_tax_amounts.as_ref().and_then(Value::as_object) {
                    if !manual_tax_amounts.is_empty() {
                        let mut results_amounts = Object::new();
                        for (tax_id_str, amounts) in extra_tax_data
                            .get("manual_tax_amounts")
                            .and_then(Value::as_object)
                            .unwrap_or(&Object::new())
                        {
                            let mut new_amounts = match amounts {
                                Value::Object(new_amounts) => new_amounts.clone(),
                                _ => Object::new(),
                            };
                            if amounts.contains_key("tax_amount") {
                                let value = amounts.get("tax_amount").and_then(Value::as_f64).unwrap_or(0.0);
                                new_amounts.insert("tax_amount".to_string(), Value::from(value / delta_rate));
                            }
                            if amounts.contains_key("base_amount") {
                                let value = amounts.get("base_amount").and_then(Value::as_f64).unwrap_or(0.0);
                                new_amounts.insert("base_amount".to_string(), Value::from(value / delta_rate));
                            }
                            results_amounts.insert(tax_id_str.clone(), Value::Object(new_amounts));
                        }
                        results.insert("manual_tax_amounts".to_string(), Value::Object(results_amounts));
                    }
                }
            }
        }
        Ok(Ret::Value(Value::Object(results)))
    }
}

method! {
    /// `_reverse_quantity_base_line_extra_tax_data(extra_tax_data)` —
    /// `@api.model` (account_tax.py:1486): reverse all sign in extra_tax_data
    /// using the quantity.
    pub async fn _reverse_quantity_base_line_extra_tax_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        let mut p = Params::new(args, kwargs);
        let extra_tax_data: Value = p.get("extra_tax_data", Value::Null)?;
        p.done()?;
        if !extra_tax_data.is_truthy() {
            return Ok(Ret::Value(Value::Null));
        }
        // copy.deepcopy(extra_tax_data)
        let mut new_extra_tax_data = extra_tax_data
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("extra_tax_data must be a dict"))?;
        for field_name in ["quantity", "manual_total_excluded_currency", "manual_total_excluded"] {
            if new_extra_tax_data.get(field_name).map(Value::is_truthy).unwrap_or(false) {
                let value = new_extra_tax_data.get(field_name).and_then(Value::as_f64).unwrap_or(0.0);
                new_extra_tax_data.insert(field_name.to_string(), Value::from(-value));
            }
        }
        if new_extra_tax_data.get("manual_tax_amounts").map(Value::is_truthy).unwrap_or(false) {
            let Some(Value::Object(amounts)) = new_extra_tax_data.get_mut("manual_tax_amounts") else {
                return Err(OdooError::internal("manual_tax_amounts must be a dict"));
            };
            for (_tax_id_str, current_manual_tax_amounts) in amounts.iter_mut() {
                let Value::Object(current) = current_manual_tax_amounts else {
                    return Err(OdooError::internal("manual_tax_amounts values must be dicts"));
                };
                for suffix in ["_currency", ""] {
                    for prefix in ["base", "tax"] {
                        let field_name = format!("{prefix}_amount{suffix}");
                        if current.get(&field_name).map(Value::is_truthy).unwrap_or(false) {
                            let value = current.get(&field_name).and_then(Value::as_f64).unwrap_or(0.0);
                            current.insert(field_name, Value::from(-value));
                        }
                    }
                }
            }
        }
        Ok(Ret::Value(Value::Object(new_extra_tax_data)))
    }
}

method! {
    /// `_turn_base_line_is_refund_flag_off(base_line)` (account_tax.py:1512):
    /// reverse the sign of the quantity plus all data in tax details.
    pub async fn _turn_base_line_is_refund_flag_off(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        let mut p = Params::new(args, kwargs);
        let base_line: Value = p.get("base_line", Value::Null)?;
        p.done()?;
        let base_line = base_line
            .as_object()
            .ok_or_else(|| OdooError::internal("base_line must be a dict"))?;
        if !field(base_line, "is_refund")?.is_truthy() {
            return Ok(Ret::Value(Value::Object(base_line.clone())));
        }

        let quantity = field(base_line, "quantity")?.to_f64().unwrap_or(0.0);
        let mut new_base_line = base_line.clone();
        new_base_line.insert("quantity".to_string(), Value::from(-quantity));
        new_base_line.insert("is_refund".to_string(), Value::Bool(false));

        let tax_details = field(&new_base_line, "tax_details")?
            .as_object()
            .ok_or_else(|| OdooError::internal("base_line['tax_details'] must be a dict"))?
            .clone();
        let mut new_tax_details = Object::new();
        for prefix in ["raw_", ""] {
            for field_name in ["total_excluded", "total_included"] {
                for suffix in ["_currency", ""] {
                    let key = format!("{prefix}{field_name}{suffix}");
                    let value = tax_details
                        .get(&key)
                        .and_then(Value::as_f64)
                        .ok_or_else(|| OdooError::internal(format!("KeyError: {key:?}")))?;
                    new_tax_details.insert(key, Value::from(-value));
                }
            }
        }
        for suffix in ["_currency", ""] {
            let key = format!("delta_total_excluded{suffix}");
            let value = tax_details
                .get(&key)
                .and_then(Value::as_f64)
                .ok_or_else(|| OdooError::internal(format!("KeyError: {key:?}")))?;
            new_tax_details.insert(key, Value::from(-value));
        }

        let tax_details_taxes_data = tax_details
            .get("taxes_data")
            .and_then(Value::as_slice)
            .ok_or_else(|| OdooError::internal("KeyError: 'taxes_data'"))?;
        let mut new_taxes_data = Vec::new();
        for tax_data in tax_details_taxes_data {
            let tax_data = tax_data
                .as_object()
                .ok_or_else(|| OdooError::internal("taxes_data entries must be dicts"))?;
            let mut new_tax_data = tax_data.clone();
            for prefix in ["raw_", ""] {
                for suffix in ["_currency", ""] {
                    for field_name in ["base_amount", "tax_amount"] {
                        let key = format!("{prefix}{field_name}{suffix}");
                        let value = tax_data
                            .get(&key)
                            .and_then(Value::as_f64)
                            .ok_or_else(|| OdooError::internal(format!("KeyError: {key:?}")))?;
                        new_tax_data.insert(key, Value::from(-value));
                    }
                }
            }
            new_taxes_data.push(Value::Object(new_tax_data));
        }
        new_tax_details.insert("taxes_data".to_string(), Value::from_vec(new_taxes_data));
        new_base_line.insert("tax_details".to_string(), Value::Object(new_tax_details));

        Ok(Ret::Value(Value::Object(new_base_line)))
    }
}
