//! The document-import tax-retrieval plans of
//! `odoo/addons/account/models/account_tax.py` lines 5066-5240 (unit
//! account-mdl-account_tax_5): `_import_retrieve_tax_from_account_default_tax`,
//! `_import_retrieve_tax_from_predicted_tax`,
//! `_import_retrieve_tax_from_price_include_exclude`,
//! `_import_retrieve_tax_from_fixed_allowance_charge` and
//! `_import_retrieve_tax`.
//!
//! The plans and criteria are Python-only data (never stored), but they
//! travel through dynamic calls: a plan entry is the *name* of an
//! `account.tax` method taking `tax_values`, and the criteria dict carries
//! either a static `domain` or a `search_method` — the name of the nested
//! `search_fixed_tax_fuzzy` closure of `_import_retrieve_tax_from_fixed_allowance_charge`,
//! resolved locally by `_import_retrieve_tax` (see the module documentation
//! of `account_tax_5`, "Deviations").

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;

use super::{
    call_value, dumps_sorted_ascii, ids_of_value, ids_value, recs_of_value, record_id_value, req_object, req_object_mut,
};

// ---------------------------------------------------------------------------
// The nested `search_fixed_tax_fuzzy` closure (account_tax.py:5124): the port
// resolves it by this marker name inside the criteria dicts.
// ---------------------------------------------------------------------------

/// The `search_method` marker of the criteria
/// `_import_retrieve_tax_from_fixed_allowance_charge` returns: the port of
/// its nested `search_fixed_tax_fuzzy` closure, resolved locally by
/// `_import_retrieve_tax` (a closure cannot travel through a `Value`,
/// contract §13).
pub(crate) const SEARCH_FIXED_TAX_FUZZY: &str = "search_fixed_tax_fuzzy";

/// The nested `search_fixed_tax_fuzzy(values)` closure
/// (account_tax.py:5124-5143): the fixed tax whose amount matches the
/// calculated amount within a cent and whose name fuzzily matches the
/// charge reason. The captured variables (`company_id`, `type_tax_use`,
/// `calculated_amount`, `reason`) travel in the ``values`` dict, which also
/// carries the criteria and the `static_domain` the Python caller merges in.
/// Returns the ids of the found tax, or a falsy value like the Python
/// `return self` of an `api.model` call on the empty recordset.
async fn search_fixed_tax_fuzzy(recs: &Records, values: &Object) -> OdooResult<Value> {
    let company_id = values.get("company_id").cloned().unwrap_or(Value::Bool(false));
    let type_tax_use = values.get("type_tax_use").cloned().unwrap_or(Value::Bool(false));
    let calculated_amount = values
        .get("calculated_amount")
        .and_then(Value::to_f64)
        .unwrap_or(0.0);
    let reason = values
        .get("reason")
        .map(Value::to_string)
        .unwrap_or_default();

    let domain = Value::from_vec(vec![
        v!(["company_id", "in", v!([company_id, false])]),
        v!(["amount_type", "=", "fixed"]),
        v!(["type_tax_use", "=", type_tax_use]),
        v!(["amount", ">=", calculated_amount - 0.01]),
        v!(["amount", "<=", calculated_amount + 0.01]),
    ]);
    let candidate_taxes = recs.search(&domain, 0, None, None).await?;

    // `if not candidate_taxes: return self` — an empty recordset is falsy
    if candidate_taxes.is_empty() {
        return Ok(Value::Bool(false));
    }
    if candidate_taxes.len() == 1 {
        return Ok(ids_value(&candidate_taxes));
    }
    for tax in candidate_taxes.iter() {
        let tax_name = tax.get("name").await?.to_string();
        let tax_name = tax_name.trim().to_lowercase();
        if tax_name.contains(&reason) || reason.contains(&tax_name) {
            return Ok(ids_value(&tax));
        }
    }
    Ok(Value::Bool(false))
}

// ---------------------------------------------------------------------------
// The plan functions (account_tax.py:5066-5157)
// ---------------------------------------------------------------------------

method! {
    /// `_import_retrieve_tax_from_account_default_tax(self, tax_values)`
    /// (account_tax.py:5066), `@api.model`: the plan matching the taxes of
    /// the account carried by the tax values.
    pub async fn _import_retrieve_tax_from_account_default_tax(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let tax_values: Value = p.get("tax_values", Value::Bool(false))?;
        p.done()?;

        // account = tax_values.get('account')
        let account = tax_values.get("account").cloned().unwrap_or(Value::Bool(false));
        if !account.is_truthy() {
            return Ok(Ret::None);
        }
        // if not account.tax_ids: return
        let account_recs = recs_of_value(&account, &recs.model("account.account"));
        let tax_ids = account_recs.recs("tax_ids").await?;
        if tax_ids.is_empty() {
            return Ok(Ret::None);
        }
        // return {'criteria': [{'domain': [('id', 'in', account.tax_ids.ids)]}]}
        let domain = v!(["id", "in", ids_value(&tax_ids)]);
        Ok(Ret::Value(vals! {"criteria": v!([v!({"domain": domain})])}.into()))
    }
}

method! {
    /// `_import_retrieve_tax_from_predicted_tax(self, tax_values)`
    /// (account_tax.py:5078), `@api.model`: the plan matching the taxes the
    /// document prediction carried.
    pub async fn _import_retrieve_tax_from_predicted_tax(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let tax_values: Value = p.get("tax_values", Value::Bool(false))?;
        p.done()?;

        // predicted_tax_ids = tax_values.get('predicted_tax_ids')
        let predicted_tax_ids = tax_values.get("predicted_tax_ids").cloned().unwrap_or(Value::Bool(false));
        if !predicted_tax_ids.is_truthy() {
            return Ok(Ret::None);
        }
        // return {'criteria': [{'domain': [('id', 'in', predicted_tax_ids.ids)]}]}
        let ids = Value::from_vec(
            ids_of_value(&predicted_tax_ids)
                .iter()
                .filter_map(|id| id.as_i64().map(Value::Int))
                .collect::<Vec<_>>(),
        );
        let domain = v!(["id", "in", ids]);
        Ok(Ret::Value(vals! {"criteria": v!([v!({"domain": domain})])}.into()))
    }
}

method! {
    /// `_import_retrieve_tax_from_price_include_exclude(self, tax_values)`
    /// (account_tax.py:5090), `@api.model`: the plan matching the taxes by
    /// price-includedness, narrowed by the fiscal position when the document
    /// carried one.
    pub async fn _import_retrieve_tax_from_price_include_exclude(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let tax_values: Value = p.get("tax_values", Value::Bool(false))?;
        p.done()?;

        let price_include = tax_values.get("price_include").cloned().unwrap_or(Value::Null);
        let fiscal_position = tax_values.get("fiscal_position").cloned().unwrap_or(Value::Bool(false));

        // fpos_domain = []
        let mut fpos_domain: Option<Domain> = None;
        if fiscal_position.is_truthy() {
            let fiscal_position_recs = recs_of_value(&fiscal_position, &recs.model("account.fiscal.position"));
            let fiscal_position_id = record_id_value(&fiscal_position, "fiscal_position")?;
            fpos_domain = Some(Domain::condition("fiscal_position_ids", "=", fiscal_position_id));
            if fiscal_position_recs.get("is_domestic").await?.is_truthy() {
                // fpos_domain |= Domain('fiscal_position_ids', '=', False)
                let position = fpos_domain.take().expect("fpos_domain");
                fpos_domain =
                    Some(position.or_(Domain::condition("fiscal_position_ids", "=", Value::Bool(false))));
            }
        }
        let fpos_leaves = fpos_domain.map(|domain| domain.iter_legacy()).unwrap_or_default();

        let mut criteria: Vec<Value> = Vec::new();
        // if not price_include: ...
        if !price_include.is_truthy() {
            if !fpos_leaves.is_empty() {
                let mut domain = vec![v!(["price_include", "=", false])];
                domain.extend(fpos_leaves.iter().cloned());
                criteria.push(vals! {"domain": Value::from_vec(domain)}.into());
            }
            criteria.push(vals! {"domain": v!([v!(["price_include", "=", false])])}.into());
        }
        // if price_include is None or price_include: ...
        if price_include.is_null() || price_include.is_truthy() {
            if !fpos_leaves.is_empty() {
                let mut domain = vec![v!(["price_include", "=", true])];
                domain.extend(fpos_leaves.iter().cloned());
                criteria.push(vals! {"domain": Value::from_vec(domain)}.into());
            }
            criteria.push(vals! {"domain": v!([v!(["price_include", "=", true])])}.into());
        }

        Ok(Ret::Value(vals! {"criteria": Value::from_vec(criteria)}.into()))
    }
}

method! {
    /// `_import_retrieve_tax_from_fixed_allowance_charge(self, tax_values)`
    /// (account_tax.py:5113), `@api.model`: the plan matching a fixed
    /// allowance/charge tax by amount and reason, through the fuzzy search
    /// of [`search_fixed_tax_fuzzy`].
    ///
    /// The Python criteria carry the nested `search_fixed_tax_fuzzy`
    /// *closure*; the port carries its marker name and the captured
    /// variables (`company_id`, `type_tax_use`, `calculated_amount`,
    /// `reason`) instead — `_import_retrieve_tax` resolves the marker
    /// locally, and its `cache_key` stays the Python tuple
    /// `(company_id, type_tax_use, calculated_amount, reason)`.
    pub async fn _import_retrieve_tax_from_fixed_allowance_charge(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let tax_values: Value = p.get("tax_values", Value::Bool(false))?;
        p.done()?;

        // if tax_values.get('amount_type') != 'fixed': return
        let amount_type = tax_values.get("amount_type").cloned().unwrap_or(Value::Null);
        if !amount_type.py_eq(&v!("fixed")) {
            return Ok(Ret::None);
        }

        // invoice = tax_values.get('invoice_predictive', {}).get('invoice')
        let invoice_predictive = tax_values.get("invoice_predictive").cloned().unwrap_or(Value::Object(Object::new()));
        let invoice = req_object(&invoice_predictive, "invoice_predictive")?
            .get("invoice")
            .cloned()
            .unwrap_or(Value::Bool(false));
        // company_id = invoice.company_id.id if invoice else self.env.company.id
        let company_id = if invoice.is_truthy() {
            let invoice_recs = recs_of_value(&invoice, &recs.model("account.move"));
            let invoice_company = invoice_recs.recs("company_id").await?;
            record_id_value(&ids_value(&invoice_company), "invoice.company_id")?
        } else {
            let env_company = recs.env().company().await?;
            record_id_value(&ids_value(&env_company), "env.company")?
        };
        let calculated_amount = tax_values.get("amount").and_then(Value::to_f64).unwrap_or(0.0);
        let reason = tax_values
            .get("name")
            .map(|name| {
                let name = name.to_string();
                name.trim().to_lowercase()
            })
            .unwrap_or_default();
        let type_tax_use = tax_values.get("type_tax_use").cloned().unwrap_or(Value::Bool(false));

        // ignore values param as it has a flawed static_domain, but we have
        // to use it in the function signature
        // (the closure became `search_fixed_tax_fuzzy`, see above)

        // cache_key = (company_id, type_tax_use, calculated_amount, reason)
        let cache_key = Value::from_vec(vec![
            company_id.clone(),
            type_tax_use.clone(),
            Value::from(calculated_amount),
            Value::from(reason.clone()),
        ]);

        Ok(Ret::Value(vals! {
            "criteria": v!([v!({
                "search_method": SEARCH_FIXED_TAX_FUZZY,
                "cache_key": cache_key,
                "company_id": company_id,
                "type_tax_use": type_tax_use,
                "calculated_amount": calculated_amount,
                "reason": reason,
            })]),
        }
        .into()))
    }
}

// ---------------------------------------------------------------------------
// _import_retrieve_tax (account_tax.py:5160-5240)
// ---------------------------------------------------------------------------

method! {
    /// `_import_retrieve_tax(self, search_plan, company, tax_values_list)`
    /// (account_tax.py:5160), `@api.model`: run the search plans on the tax
    /// values until each one matches a tax.
    ///
    /// The Python `search_plan` is a list of plan *callables*; the port takes
    /// the names of the `account.tax` plan methods (dispatched dynamically).
    /// Python mutates every `tax_values` dict in place and returns `None`;
    /// the port returns the updated `tax_values_list` instead.
    pub async fn _import_retrieve_tax(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let search_plan: Value = p.get("search_plan", Value::Bool(false))?;
        let company: Value = p.get("company", Value::Bool(false))?;
        let tax_values_list: Value = p.get("tax_values_list", Value::Bool(false))?;
        p.done()?;

        // cache = self.env.cr.cache.setdefault('retrieved_tax_map', {}) \
        //     .setdefault(company.id, {})
        let company_id = record_id_value(&company, "company")?;
        let company_cache_key = dumps_sorted_ascii(&company_id);
        let read_cache = |key: &str| -> Option<Value> {
            let guard = recs.env().cr().cache.lock().expect("cursor cache");
            guard
                .get("retrieved_tax_map")
                .and_then(|map| map.as_object())
                .and_then(|map| map.get(&company_cache_key))
                .and_then(|map| map.as_object())
                .and_then(|map| map.get(key))
                .cloned()
        };
        let write_cache = |key: &str, tax: Value| {
            let mut guard = recs.env().cr().cache.lock().expect("cursor cache");
            let map = guard
                .entry("retrieved_tax_map".to_string())
                .or_insert_with(|| Value::Object(Object::new()));
            let map = map
                .as_object_mut()
                .expect("cr.cache['retrieved_tax_map'] must be a dict");
            let company_map = map
                .entry(company_cache_key.clone())
                .or_insert_with(|| Value::Object(Object::new()));
            let company_map = company_map
                .as_object_mut()
                .expect("cr.cache['retrieved_tax_map'][company_id] must be a dict");
            company_map.insert(key.to_string(), tax);
        };

        // static_domain = Domain(self._check_company_domain(company))
        let check_company_domain =
            call_value(recs.call("_check_company_domain", &[company.clone()], &Object::new()).await?);
        let static_domain = Domain::new(&check_company_domain)?;
        let company_recs = recs_of_value(&company, &recs.model("res.company"));
        let tax_model = recs.model("account.tax");

        let mut tax_values_list = tax_values_list;
        {
            let items = tax_values_list
                .as_array_mut()
                .ok_or_else(|| OdooError::internal("tax_values_list must be a list"))?;
            for tax_values in items.iter_mut() {
                // if tax_values.get('tax'): continue
                if tax_values.get("tax").map(|value| value.is_truthy()).unwrap_or(false) {
                    continue;
                }

                // tax_domain = Domain('amount_type', '=', tax_values['amount_type'])
                //            & Domain('type_tax_use', '=', tax_values['type_tax_use'])
                let amount_type = tax_values
                    .get("amount_type")
                    .cloned()
                    .ok_or_else(|| OdooError::internal("KeyError: tax_values['amount_type']"))?;
                let type_tax_use = tax_values
                    .get("type_tax_use")
                    .cloned()
                    .ok_or_else(|| OdooError::internal("KeyError: tax_values['type_tax_use']"))?;
                let mut tax_domain = Domain::condition("amount_type", "=", amount_type)
                    .and_(Domain::condition("type_tax_use", "=", type_tax_use));

                // ubl_cii_tax_category_code =
                //     'ubl_cii_tax_category_code' in self._fields
                //     and tax_values.get('ubl_cii_tax_category_code')
                let has_ubl_field = recs.contains_field("ubl_cii_tax_category_code");
                let ubl_cii_tax_category_code = if has_ubl_field {
                    tax_values
                        .get("ubl_cii_tax_category_code")
                        .cloned()
                        .unwrap_or(Value::Null)
                } else {
                    Value::Bool(false)
                };

                // if tax_values['amount'] or ubl_cii_tax_category_code != 'AE':
                let amount = tax_values
                    .get("amount")
                    .cloned()
                    .ok_or_else(|| OdooError::internal("KeyError: tax_values['amount']"))?;
                if amount.is_truthy() || !ubl_cii_tax_category_code.py_eq(&v!("AE")) {
                    tax_domain = tax_domain.and_(Domain::condition("amount", "=", amount));
                } else {
                    // Reverse charge taxes can be reported as 0% in the
                    // document even though the tax itself isn't, so ignore
                    // the amount and rely on the category code instead.
                    tax_domain = tax_domain.and_(Domain::condition("ubl_cii_tax_category_code", "=", v!("AE")));
                }
                let mut orders: Vec<&str> = vec!["sequence", "id"];

                // if invoice_predictive := tax_values.get('invoice_predictive'):
                if let Some(invoice_predictive) =
                    tax_values.get("invoice_predictive").filter(|value| value.is_truthy()).cloned()
                {
                    let fiscal_position =
                        tax_values.get("fiscal_position").cloned().unwrap_or(Value::Bool(false));
                    let country = if fiscal_position.is_truthy() {
                        let fiscal_position_recs =
                            recs_of_value(&fiscal_position, &recs.model("account.fiscal.position"));
                        let foreign_vat = fiscal_position_recs.get("foreign_vat").await?;
                        if foreign_vat.is_truthy() {
                            // country = fiscal_position.country_id
                            fiscal_position_recs.recs("country_id").await?
                        } else {
                            // country = invoice_predictive['invoice'].tax_country_id
                            let invoice = req_object(&invoice_predictive, "invoice_predictive")?
                                .get("invoice")
                                .cloned()
                                .unwrap_or(Value::Bool(false));
                            recs_of_value(&invoice, &recs.model("account.move"))
                                .recs("tax_country_id")
                                .await?
                        }
                    } else {
                        // country = invoice_predictive['invoice'].tax_country_id
                        let invoice = req_object(&invoice_predictive, "invoice_predictive")?
                            .get("invoice")
                            .cloned()
                            .unwrap_or(Value::Bool(false));
                        recs_of_value(&invoice, &recs.model("account.move"))
                            .recs("tax_country_id")
                            .await?
                    };
                    let country_id = record_id_value(&ids_value(&country), "country")?;
                    tax_domain = tax_domain.and_(Domain::condition("country_id", "=", country_id));
                }
                // if name := tax_values.get('name'):
                if let Some(name) = tax_values.get("name").filter(|value| value.is_truthy()).cloned() {
                    tax_domain = tax_domain.and_(Domain::condition("name", "=", name));
                }
                // if tax_exigibility := tax_values.get('tax_exigibility'):
                if let Some(tax_exigibility) =
                    tax_values.get("tax_exigibility").filter(|value| value.is_truthy()).cloned()
                {
                    tax_domain = tax_domain.and_(Domain::condition("tax_exigibility", "=", tax_exigibility));
                }
                // if ubl_cii_tax_category_code:
                if ubl_cii_tax_category_code.is_truthy() {
                    let mut allowed_tax_category_codes = vec![ubl_cii_tax_category_code.clone(), v!(false)];
                    // if company.vat_disabled and ubl_cii_tax_category_code != 'O':
                    let vat_disabled = company_recs.get("vat_disabled").await?.is_truthy();
                    if vat_disabled && !ubl_cii_tax_category_code.py_eq(&v!("O")) {
                        allowed_tax_category_codes.push(v!("O"));
                    }
                    tax_domain = tax_domain.and_(Domain::condition(
                        "ubl_cii_tax_category_code",
                        "in",
                        Value::from_vec(allowed_tax_category_codes),
                    ));
                    orders.insert(0, "ubl_cii_tax_category_code");
                }
                // if extra_domain := tax_values.get("extra_domain"):
                if let Some(extra_domain) =
                    tax_values.get("extra_domain").filter(|value| value.is_truthy()).cloned()
                {
                    tax_domain = tax_domain.and_(Domain::new(&extra_domain)?);
                }

                let tax_domain_repr = dumps_sorted_ascii(&Value::from_vec(tax_domain.iter_legacy()));

                // for plan in search_plan:
                let plan_entries = search_plan
                    .as_slice()
                    .ok_or_else(|| OdooError::internal("search_plan must be a list"))?
                    .to_vec();
                for plan_entry in plan_entries {
                    let plan_name = plan_entry
                        .as_str()
                        .ok_or_else(|| OdooError::internal("search_plan entries must be account.tax method names"))?;
                    // tax = None; plan_values = plan(tax_values)
                    let mut tax = Value::Bool(false);
                    let plan_values = call_value(recs.call(plan_name, &[tax_values.clone()], &Object::new()).await?);
                    // if not plan_values: continue
                    if !plan_values.is_truthy() {
                        continue;
                    }
                    let criteria_list = req_object(&plan_values, "plan_values")?
                        .get("criteria")
                        .and_then(Value::as_slice)
                        .ok_or_else(|| OdooError::internal("KeyError: plan_values['criteria']"))?
                        .to_vec();

                    for criteria in criteria_list {
                        let criteria = req_object(&criteria, "criteria")?;
                        let criteria_domain = criteria.get("domain").cloned().unwrap_or(Value::Bool(false));
                        let search_method = criteria.get("search_method").cloned();

                        // domain = tax_domain & Domain(domain)
                        // cache_key = repr(domain.optimize(self.env['account.tax']))
                        // — or, for a search_method criterion:
                        // cache_key = criteria.get('cache_key');
                        // cache_key = (cache_key, str(tax_domain))
                        let domain: Option<(Domain, String)> = if criteria_domain.is_truthy() {
                            let combined = tax_domain.clone().and_(Domain::new(&criteria_domain)?);
                            let optimized = combined.optimize(&tax_model).await?;
                            let key = dumps_sorted_ascii(&Value::from_vec(optimized.iter_legacy()));
                            Some((combined, key))
                        } else {
                            None
                        };
                        let cache_key: Option<String> = match &domain {
                            Some((_, key)) => Some(key.clone()),
                            None => match criteria.get("cache_key").filter(|value| value.is_truthy()) {
                                Some(cache_key) => {
                                    Some(format!("{},{}", dumps_sorted_ascii(cache_key), tax_domain_repr))
                                }
                                None => None,
                            },
                        };

                        // Look at the cache if the value has already been
                        // tested with this key.
                        if let Some(key) = &cache_key {
                            if let Some(cached) = read_cache(key) {
                                if cached.is_truthy() {
                                    req_object_mut(tax_values, "tax_values")?.insert("tax".to_string(), cached.clone());
                                    tax = cached;
                                    break;
                                } else {
                                    continue;
                                }
                            }
                        }

                        if let Some((combined, _)) = &domain {
                            // full_domain = static_domain & Domain(domain)
                            // tax = self.search(full_domain, order=','.join(orders), limit=1)
                            let full_domain = static_domain.clone().and_(combined.clone());
                            let order = orders.join(",");
                            let found = recs
                                .search(&Value::from_vec(full_domain.iter_legacy()), 0, Some(1), Some(order.as_str()))
                                .await?;
                            tax = ids_value(&found);
                        } else if let Some(search_method) = &search_method {
                            // tax = search_method({
                            //     **criteria,
                            //     'static_domain': tax_domain & static_domain,
                            // })
                            let method_name = search_method.as_str().ok_or_else(|| {
                                OdooError::internal("criteria['search_method'] must be a method name")
                            })?;
                            if method_name == SEARCH_FIXED_TAX_FUZZY {
                                let mut values = criteria.clone();
                                let static_combined = tax_domain.clone().and_(static_domain.clone());
                                values
                                    .insert("static_domain".to_string(), Value::from_vec(static_combined.iter_legacy()));
                                tax = search_fixed_tax_fuzzy(recs, &values).await?;
                            } else {
                                todo!(
                                    "TODO(port): account_tax.py:5228 uses the caller-provided \
                                     search_method closure {method_name:?} (a closure has no Value \
                                     representation, contract §13)"
                                );
                            }
                        }

                        if let Some(key) = &cache_key {
                            write_cache(key, tax.clone());
                        }
                        // if tax: tax_values['tax'] = tax; break
                        if tax.is_truthy() {
                            req_object_mut(tax_values, "tax_values")?.insert("tax".to_string(), tax.clone());
                            break;
                        }
                    }

                    // if tax: break
                    if tax.is_truthy() {
                        break;
                    }
                }
            }
        }
        Ok(Ret::Value(tax_values_list))
    }
}

// ---------------------------------------------------------------------------
// Tests (null-cursor fixtures; see the entry file)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    use std::collections::HashMap;
    use std::sync::Arc;

    use odoo::sql_db::Cursor;
    use odoo_orm::addon::ModelDef as _;
    use odoo_orm::environments::Environment;
    use odoo_orm::fields::{FieldDef, SelectionSpec};
    use odoo_orm::identifiers::Id;
    use odoo_orm::method::Method;
    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
    use odoo_orm::registry::Registry;

    // the extension of the parent module (this submodule is a child of it)
    use super::super::AccountTaxPart5;

    /// Set the field up on its model (`Field._setup_attrs__`), like the
    /// registry composition does.
    fn defined(model: &str, field: FieldDef) -> FieldDef {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(model, &name);
        field
    }

    /// Install the given overrides over the base method chains, most-derived
    /// first, like the registry composition does.
    fn install(mut class: ModelClass, overrides: Vec<Method>) -> ModelClass {
        let mut names: Vec<String> = Vec::new();
        let mut grouped: HashMap<String, Vec<Method>> = HashMap::new();
        for method in overrides {
            let name = method.name.to_string();
            if !grouped.contains_key(&name) {
                names.push(name.clone());
            }
            grouped.entry(name).or_default().push(method);
        }
        for method in odoo_orm::models::base_model_methods() {
            let name = method.name.to_string();
            if !grouped.contains_key(&name) {
                names.push(name.clone());
            }
            grouped.entry(name).or_default().push(method);
        }
        for name in names {
            let list = grouped.remove(&name).unwrap_or_default();
            class.methods.insert(name, Arc::new(MethodChain::from_methods(list)));
        }
        class
    }

    /// A minimal class with the given fields (set up), for the comodels the
    /// methods touch.
    fn stub_class(name: &str, fields: Vec<FieldDef>) -> ModelClass {
        let mut class = ModelClass::new(name, ModelMeta::new(name));
        for field in fields {
            class.fields.insert(field.name.clone(), defined(name, field));
        }
        class.fields.insert("id".to_string(), defined(name, FieldDef::id()));
        install(class, Vec::new())
    }

    /// The unit's `account.tax` class, with the fields the tested methods
    /// read and search on, its methods installed over the base ones.
    fn tax_class() -> ModelClass {
        let mut class = ModelClass::new("account.tax", ModelMeta::extending(&["account.tax"]));
        for field in [
            FieldDef::char("name"),
            FieldDef::selection(
                "amount_type",
                SelectionSpec::Static(vec![
                    ("group".into(), "Group of Taxes".into()),
                    ("fixed".into(), "Fixed".into()),
                    ("percent".into(), "Percentage".into()),
                    ("division".into(), "Percentage Tax Included".into()),
                ]),
            ),
            FieldDef::selection(
                "type_tax_use",
                SelectionSpec::Static(vec![
                    ("sale".into(), "Sales".into()),
                    ("purchase".into(), "Purchases".into()),
                    ("none".into(), "None".into()),
                ]),
            ),
            FieldDef::float("amount"),
            FieldDef::boolean("price_include"),
            FieldDef::boolean("tax_exigibility"),
            FieldDef::integer("sequence"),
            FieldDef::many2one("company_id", "res.company"),
        ] {
            class.fields.insert(field.name.clone(), defined("account.tax", field));
        }
        class.fields.insert("id".to_string(), defined("account.tax", FieldDef::id()));
        let mut methods = AccountTaxPart5.methods();
        // the `_check_company_domain` of `account.tax` is the unit
        // account-mdl-account_tax_2 registration of
        // `models.check_company_domain_parent_of`; units cannot reference
        // each other, so the fixture registers the same function here.
        methods.push(Method::new("_check_company_domain", fake_check_company_domain));
        install(class, methods)
    }

    /// The fixture `_check_company_domain`:
    /// `models.check_company_domain_parent_of` (account_tax.py:61).
    fn fake_check_company_domain<'a>(
        recs: &'a Records,
        args: &'a [Value],
        kwargs: &'a Object,
        _cx: &'a mut odoo_orm::method::MethodCtx,
    ) -> odoo_orm::method::BoxedMethod<'a> {
        Box::pin(async move {
            let mut p = Params::new(args, kwargs);
            let companies: Value = p.get("companies", Value::Null)?;
            p.done()?;
            let domain = odoo_orm::models_company::check_company_domain_parent_of(recs, &companies).await?;
            Ok(Ret::Value(domain))
        })
    }

    /// A registry with `account.tax` and the stubs the plans touch, on a
    /// null-cursor superuser environment.
    fn test_env() -> Environment {
        let mut registry = Registry::init("test_db", Vec::new());
        registry.set_model("account.tax", Arc::new(tax_class()));
        registry.set_model(
            "res.company",
            Arc::new(stub_class(
                "res.company",
                vec![
                    FieldDef::many2one("parent_id", "res.company"),
                    FieldDef::boolean("vat_disabled"),
                    FieldDef::char("parent_path"),
                ],
            )),
        );
        registry.set_model(
            "account.account",
            Arc::new(stub_class(
                "account.account",
                vec![FieldDef::many2many(
                    "tax_ids",
                    "account.tax",
                    "account_account_tax_default_rel",
                    "account_id",
                    "tax_id",
                )],
            )),
        );
        registry.set_model(
            "account.move",
            Arc::new(stub_class(
                "account.move",
                vec![
                    FieldDef::many2one("company_id", "res.company"),
                    FieldDef::many2one("tax_country_id", "res.country"),
                ],
            )),
        );
        registry.set_model(
            "account.fiscal.position",
            Arc::new(stub_class(
                "account.fiscal.position",
                vec![
                    FieldDef::boolean("is_domestic"),
                    FieldDef::char("foreign_vat"),
                    FieldDef::many2one("country_id", "res.country"),
                ],
            )),
        );
        registry.set_model("res.country", Arc::new(stub_class("res.country", vec![FieldDef::char("name")])));
        Environment::new(Cursor::null("test_db"), odoo::init::SUPERUSER_ID, Object::new(), true, Arc::new(registry))
            .expect("environment")
    }

    /// Seed a `res.company` record the plans and the company domain read.
    async fn seed_company(env: &Environment, id: i64) {
        env.model("res.company").browse(vec![Id::Db(id)]).update_cache(
            vals! {"parent_id": v!(false), "parent_path": v!("/"), "vat_disabled": v!(false)},
            false,
        ).await.expect("seed the company");
    }

    /// The criteria of a plan result, read back from its `Value` dict.
    fn criteria_of(ret: Ret) -> Vec<Value> {
        let Ret::Value(result) = ret else {
            panic!("the plan must return a dict or None");
        };
        result
            .get("criteria")
            .and_then(Value::as_slice)
            .expect("criteria")
            .to_vec()
    }

    /// `_import_retrieve_tax_from_account_default_tax` (account_tax.py:5066).
    #[tokio::test]
    async fn test_import_retrieve_tax_from_account_default_tax() {
        let env = test_env();
        // no account in the tax values: no plan
        let recs = env.model("account.tax");
        let ret = recs
            .call("_import_retrieve_tax_from_account_default_tax", &[v!({"type_tax_use": "sale"})], &Object::new())
            .await
            .expect("plan");
        assert!(matches!(ret, Ret::None));

        // an account without taxes (an unseeded account: the null cursor
        // returns no related row): no plan
        let ret = recs
            .call("_import_retrieve_tax_from_account_default_tax", &[v!({"account": v!(6)})], &Object::new())
            .await
            .expect("plan");
        assert!(matches!(ret, Ret::None));

        // an account with taxes: the ids domain
        env.model("account.account").browse(vec![Id::Db(5)]).update_cache(vals! {"tax_ids": v!([21, 22])}, false).await.expect("seed");
        let ret = recs
            .call("_import_retrieve_tax_from_account_default_tax", &[v!({"account": v!(5)})], &Object::new())
            .await
            .expect("plan");
        let criteria = criteria_of(ret);
        assert_eq!(criteria.len(), 1);
        assert_eq!(
            criteria[0].get("domain"),
            Some(&v!(["id", "in", v!([21, 22])])),
        );
    }

    /// `_import_retrieve_tax_from_predicted_tax` (account_tax.py:5078).
    #[tokio::test]
    async fn test_import_retrieve_tax_from_predicted_tax() {
        let env = test_env();
        let recs = env.model("account.tax");
        let ret = recs
            .call("_import_retrieve_tax_from_predicted_tax", &[v!({"amount": 5.0})], &Object::new())
            .await
            .expect("plan");
        assert!(matches!(ret, Ret::None));

        let ret = recs
            .call("_import_retrieve_tax_from_predicted_tax", &[v!({"predicted_tax_ids": v!([31, 32])})], &Object::new())
            .await
            .expect("plan");
        let criteria = criteria_of(ret);
        assert_eq!(criteria.len(), 1);
        assert_eq!(
            criteria[0].get("domain"),
            Some(&v!(["id", "in", v!([31, 32])])),
        );
    }

    /// `_import_retrieve_tax_from_price_include_exclude`
    /// (account_tax.py:5090): the criteria follow the price_include value,
    /// narrowed by the fiscal position when the document carried one.
    #[tokio::test]
    async fn test_import_retrieve_tax_from_price_include_exclude() {
        let env = test_env();
        let recs = env.model("account.tax");

        // price_include absent (None): both sides, no fiscal position
        let ret = recs
            .call("_import_retrieve_tax_from_price_include_exclude", &[v!({"amount": 5.0})], &Object::new())
            .await
            .expect("plan");
        let criteria = criteria_of(ret);
        assert_eq!(
            criteria,
            vec![
                vals! {"domain": v!([v!(["price_include", "=", false])])}.into(),
                vals! {"domain": v!([v!(["price_include", "=", true])])}.into(),
            ]
        );

        // price_include False: the excluded side only
        let ret = recs
            .call(
                "_import_retrieve_tax_from_price_include_exclude",
                &[v!({"price_include": v!(false)})],
                &Object::new(),
            )
            .await
            .expect("plan");
        assert_eq!(
            criteria_of(ret),
            vec![vals! {"domain": v!([v!(["price_include", "=", false])])}.into()],
        );

        // price_include True: the included side only
        let ret = recs
            .call(
                "_import_retrieve_tax_from_price_include_exclude",
                &[v!({"price_include": v!(true)})],
                &Object::new(),
            )
            .await
            .expect("plan");
        assert_eq!(
            criteria_of(ret),
            vec![vals! {"domain": v!([v!(["price_include", "=", true])])}.into()],
        );
    }

    /// `_import_retrieve_tax_from_price_include_exclude` with a fiscal
    /// position: the fiscal-position criteria come first, the unconstrained
    /// ones after.
    #[tokio::test]
    async fn test_import_retrieve_tax_from_price_include_exclude_with_fiscal_position() {
        let env = test_env();
        // a non-domestic fiscal position
        env.model("account.fiscal.position").browse(vec![Id::Db(3)]).update_cache(vals! {"is_domestic": v!(false)}, false).await.expect("seed");
        let recs = env.model("account.tax");
        let ret = recs
            .call(
                "_import_retrieve_tax_from_price_include_exclude",
                &[v!({"fiscal_position": v!(3)})],
                &Object::new(),
            )
            .await
            .expect("plan");
        let criteria = criteria_of(ret);
        assert_eq!(
            criteria,
            vec![
                vals! {"domain": v!([
                    v!(["price_include", "=", false]),
                    v!(["fiscal_position_ids", "=", 3]),
                ])}.into(),
                vals! {"domain": v!([v!(["price_include", "=", false])])}.into(),
                vals! {"domain": v!([
                    v!(["price_include", "=", true]),
                    v!(["fiscal_position_ids", "=", 3]),
                ])}.into(),
                vals! {"domain": v!([v!(["price_include", "=", true])])}.into(),
            ]
        );

        // a domestic fiscal position: the OR with the company-less taxes
        env.model("account.fiscal.position").browse(vec![Id::Db(3)]).update_cache(vals! {"is_domestic": v!(true)}, false).await.expect("seed");
        let ret = recs
            .call(
                "_import_retrieve_tax_from_price_include_exclude",
                &[v!({"fiscal_position": v!(3)})],
                &Object::new(),
            )
            .await
            .expect("plan");
        let criteria = criteria_of(ret);
        assert_eq!(
            criteria,
            vec![
                vals! {"domain": v!([
                    v!(["price_include", "=", false]),
                    v!("|"),
                    v!(["fiscal_position_ids", "=", 3]),
                    v!(["fiscal_position_ids", "=", false]),
                ])}.into(),
                vals! {"domain": v!([v!(["price_include", "=", false])])}.into(),
                vals! {"domain": v!([
                    v!(["price_include", "=", true]),
                    v!("|"),
                    v!(["fiscal_position_ids", "=", 3]),
                    v!(["fiscal_position_ids", "=", false]),
                ])}.into(),
                vals! {"domain": v!([v!(["price_include", "=", true])])}.into(),
            ]
        );
    }

    /// `_import_retrieve_tax_from_fixed_allowance_charge`
    /// (account_tax.py:5113): only fixed taxes get the fuzzy-search criteria.
    #[tokio::test]
    async fn test_import_retrieve_tax_from_fixed_allowance_charge() {
        let env = test_env();
        // a percent tax: no plan
        let recs = env.model("account.tax");
        let ret = recs
            .call(
                "_import_retrieve_tax_from_fixed_allowance_charge",
                &[v!({"amount_type": "percent", "amount": 10.0})],
                &Object::new(),
            )
            .await
            .expect("plan");
        assert!(matches!(ret, Ret::None));

        // a fixed charge on an invoice of company 1
        env.model("account.move").browse(vec![Id::Db(5)]).update_cache(vals! {"company_id": v!(1)}, false).await.expect("seed");
        let ret = recs
            .call(
                "_import_retrieve_tax_from_fixed_allowance_charge",
                &[v!({
                    "amount_type": "fixed",
                    "amount": 10.0,
                    "name": "  Fee ",
                    "type_tax_use": "sale",
                    "invoice_predictive": v!({"invoice": v!(5)}),
                })],
                &Object::new(),
            )
            .await
            .expect("plan");
        let criteria = criteria_of(ret);
        assert_eq!(criteria.len(), 1);
        let criteria = criteria[0].as_object().expect("criteria dict");
        assert_eq!(criteria.get("search_method"), Some(&v!(SEARCH_FIXED_TAX_FUZZY)));
        // cache_key = (company_id, type_tax_use, calculated_amount, reason)
        assert_eq!(
            criteria.get("cache_key"),
            Some(&Value::from_vec(vec![Value::Int(1), v!("sale"), Value::from(10.0), v!("fee")])),
        );
        // the captured variables of the Python closure travel in the dict
        assert_eq!(criteria.get("company_id"), Some(&Value::Int(1)));
        assert_eq!(criteria.get("calculated_amount"), Some(&Value::from(10.0)));
        assert_eq!(criteria.get("reason"), Some(&v!("fee")));
    }

    /// `_import_retrieve_tax` (account_tax.py:5160): the search runs per
    /// criteria, the miss is cached negatively, and the tax values that
    /// already carry a tax are skipped.
    #[tokio::test]
    async fn test_import_retrieve_tax_miss_and_cache() {
        let env = test_env();
        let recs = env.model("account.tax");
        let company = v!(1);
        // the company the plans and the company domain read
        seed_company(&env, 1).await;

        // an already-resolved tax value is skipped entirely
        let tax_values_list = v!([v!({"amount_type": "percent", "type_tax_use": "sale", "amount": 10.0, "tax": v!(42)})]);
        let ret = recs
            .call(
                "_import_retrieve_tax",
                &[v!(["_import_retrieve_tax_from_price_include_exclude"]), company.clone(), tax_values_list],
                &Object::new(),
            )
            .await
            .expect("run");
        let list = call_value(ret);
        let first = list.idx(0).and_then(|value| value.get("tax").cloned()).expect("tax_values entry");
        assert_eq!(first, v!(42));
        // nothing was cached: the resolved entry was skipped
        let cached = env.cr().cache.lock().expect("cache").get("retrieved_tax_map").cloned();
        assert!(cached.is_none());

        // an unresolved tax value: the search runs (no row on the null
        // cursor), no tax is set, and the miss is cached negatively
        let tax_values_list = v!([v!({
            "amount_type": "percent",
            "type_tax_use": "sale",
            "amount": 10.0,
            "name": "VAT 10%",
        })]);
        let ret = recs
            .call(
                "_import_retrieve_tax",
                &[v!(["_import_retrieve_tax_from_price_include_exclude"]), company.clone(), tax_values_list],
                &Object::new(),
            )
            .await
            .expect("run");
        let list = call_value(ret);
        let first = list.idx(0).and_then(|value| value.get("tax").cloned());
        assert!(first.is_none() || !first.unwrap().is_truthy());

        // the negative cache of the first criterion
        let guard = env.cr().cache.lock().expect("cache");
        let map = guard.get("retrieved_tax_map").expect("retrieved_tax_map");
        let map = map.as_object().expect("dict");
        let company_map = map.get("1").and_then(Value::as_object).expect("company map");
        assert_eq!(company_map.len(), 2, "the two criteria of the plan are cached");

        // a plan entry that returns no criteria (the predicted-tax plan
        // without ids) is skipped without caching anything
        let tax_values_list = v!([v!({"amount_type": "percent", "type_tax_use": "sale", "amount": 10.0})]);
        let ret = recs
            .call(
                "_import_retrieve_tax",
                &[v!(["_import_retrieve_tax_from_predicted_tax"]), company, tax_values_list],
                &Object::new(),
            )
            .await
            .expect("run");
        let list = call_value(ret);
        let first = list.idx(0).and_then(|value| value.get("tax").cloned());
        assert!(first.is_none() || !first.unwrap().is_truthy());
    }

    /// `_import_retrieve_tax` with the fuzzy plan: the `search_method`
    /// criteria of `_import_retrieve_tax_from_fixed_allowance_charge` run
    /// through the local `search_fixed_tax_fuzzy` and are cached by their
    /// `(cache_key, str(tax_domain))` pair.
    #[tokio::test]
    async fn test_import_retrieve_tax_runs_the_fuzzy_search_method() {
        let env = test_env();
        let recs = env.model("account.tax");
        seed_company(&env, 1).await;
        env.model("account.move").browse(vec![Id::Db(5)]).update_cache(
            vals! {"company_id": v!(1), "tax_country_id": v!(9)},
            false,
        ).await.expect("seed");

        let tax_values_list = v!([v!({
            "amount_type": "fixed",
            "type_tax_use": "sale",
            "amount": 10.0,
            "name": "Fee",
            "invoice_predictive": v!({"invoice": v!(5)}),
        })]);
        let ret = recs
            .call(
                "_import_retrieve_tax",
                &[v!(["_import_retrieve_tax_from_fixed_allowance_charge"]), v!(1), tax_values_list],
                &Object::new(),
            )
            .await
            .expect("run");
        let list = call_value(ret);
        let first = list.idx(0).and_then(|value| value.get("tax").cloned());
        // no fixed tax in the (empty) database: no match
        assert!(first.is_none() || !first.unwrap().is_truthy());

        // the fuzzy criterion is cached under its (cache_key, tax_domain) pair
        let guard = env.cr().cache.lock().expect("cache");
        let map = guard.get("retrieved_tax_map").and_then(Value::as_object).expect("retrieved_tax_map");
        let company_map = map.get("1").and_then(Value::as_object).expect("company map");
        assert_eq!(company_map.len(), 1);
        let key = company_map.keys().next().expect("cache key");
        assert!(key.starts_with("[1,\"sale\",10.0,\"fee\"],"), "{key}");
    }
}

