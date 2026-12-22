//! Port of `odoo/addons/account/report/account_stock_valuation_report.py`
//! (unit account-rep-account_hash_integrity_templates): the abstract model
//! `account.stock.valuation.report`, the data preparation of the stock
//! valuation report.

use odoo::prelude::*;
use odoo_orm::prelude::*;

use super::{
    amount_entry_add, currency_is_zero, f64_of, i64_of, id_or_false, pair_items, req_key, ret_object,
    ret_value,
};

/// `class StockValuationReport(models.AbstractModel)`
/// (account_stock_valuation_report.py:6): `_name =
/// 'account.stock.valuation.report'`, `_description = 'Stock Valuation'`.
pub struct StockValuationReport;

impl ModelDef for StockValuationReport {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("account.stock.valuation.report") // _name
            .description("Stock Valuation")               // _description
            .abstract_()                                  // models.AbstractModel
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("get_report_values", get_report_values).model(),
            Method::new("_normalize_report_date", _normalize_report_date),
            Method::new("_get_report_data", _get_report_data),
            Method::new("_get_balance_lines_by_account", _get_balance_lines_by_account),
            Method::new("_get_line_account_ids", _get_line_account_ids),
            Method::new("_get_extra_stock_valuation_aml_vals", _get_extra_stock_valuation_aml_vals),
            Method::new("_format_accrual_data", _format_accrual_data),
        ]
    }
}

odoo_orm::method! {
    /// `get_report_values(self, date=False)`
    /// (account_stock_valuation_report.py:11, `@api.model`).
    pub async fn get_report_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let date: Value = p.get("date", Value::Bool(false))?;
        p.done()?;
        // self.env.company.ids
        let company_ids: Vec<Value> = recs
            .env()
            .company()
            .await?
            .int_ids()?
            .into_iter()
            .map(Value::Int)
            .collect();
        let data = ret_object(
            recs.with_context(vals! {"allowed_company_ids": Value::from_vec(company_ids)})
                .call("_get_report_data", &[], &vals! {"date": date})
                .await?,
            "_get_report_data",
        )?;
        Ok(Ret::Value(v!({
            "data": Value::Object(data),
            "context": v!({}),
        })))
    }
}

odoo_orm::method! {
    /// `_normalize_report_date(self, date)`
    /// (account_stock_valuation_report.py:17).
    pub async fn _normalize_report_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let date: Value = p.get("date", Value::Bool(false))?;
        p.done()?;
        Ok(Ret::Value(normalize_report_date(recs, date).await?))
    }
}

/// The body of [`_normalize_report_date`].
pub(crate) async fn normalize_report_date(recs: &Records, date: Value) -> OdooResult<Value> {
    let mut date = date;
    // `if isinstance(date, str): date = fields.Date.from_string(date)`
    if date.as_str().is_some() {
        let parsed = odoo_orm::fields_temporal::date_from_string(&date)?;
        let Some(parsed) = parsed else {
            return Err(OdooError::internal(format!(
                "Invalid isoformat string: {}",
                date.to_string(),
            )));
        };
        date = Value::Date(parsed);
    }
    // `if date == fields.Date.context_today(self): date = False`
    let today = odoo_orm::fields_temporal::date_context_today(recs, None).await?;
    if date.py_eq(&Value::Date(today)) {
        date = Value::Bool(false);
    }
    Ok(date)
}

odoo_orm::method! {
    /// `_get_report_data(self, date=False, product_category=False, warehouse=False)`
    /// (account_stock_valuation_report.py:24).
    pub async fn _get_report_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let date: Value = p.get("date", Value::Bool(false))?;
        let product_category: Value = p.get("product_category", Value::Bool(false))?;
        let warehouse: Value = p.get("warehouse", Value::Bool(false))?;
        p.done()?;
        // the two hook parameters are unused in the Python body
        let _ = (product_category, warehouse);
        let company = recs.env().company().await?;
        let date = ret_value(
            recs.call("_normalize_report_date", &[date], &Object::new()).await?,
            "_normalize_report_date",
        )?;

        // inventory_data = company.get_inventory_value(at_date=date)
        // accounting_data = company.get_inventory_accounting_value(at_date=date)
        // — the dicts Python keys by account records travel as objects keyed
        // by account id (the company unit's port), read back in key order
        let inventory_value = ret_value(
            company.call("get_inventory_value", &[], &vals! {"at_date": date.clone()}).await?,
            "res.company.get_inventory_value",
        )?;
        let accounting_value = ret_value(
            company.call("get_inventory_accounting_value", &[], &vals! {"at_date": date.clone()}).await?,
            "res.company.get_inventory_accounting_value",
        )?;
        let inventory_data = account_value_pairs(&inventory_value, "res.company.get_inventory_value")?;
        let accounting_data = account_value_pairs(&accounting_value, "res.company.get_inventory_accounting_value")?;

        // accounts = inventory_data.keys() | accounting_data.keys()
        // account_ids = {acc.id for acc in accounts}
        // — a Python set has an arbitrary order; the port keeps the keys in
        // first-seen order (inventory_data first)
        let mut accounts: Vec<i64> = Vec::new();
        for id in inventory_data.iter().map(|(id, _)| id).chain(accounting_data.iter().map(|(id, _)| id)) {
            if !accounts.contains(id) {
                accounts.push(*id);
            }
        }
        let valuation_account_ids: std::collections::HashSet<i64> = accounts.iter().copied().collect();

        // initial_balance / ending_stock, the `defaultdict(lambda: {'value': 0})`
        // folded per account
        let mut initial_balance = report_section("Initial Balance");
        let mut initial_value = 0.0f64;
        let mut initial_touched = false;
        let mut ending_stock = report_section("Ending Stock");
        let mut ending_value = 0.0f64;
        let mut ending_touched = false;
        for account_id in &accounts {
            let opening_balance = amount_of(&accounting_data, *account_id).unwrap_or(0.0);
            let ending_balance = amount_of(&inventory_data, *account_id).unwrap_or(0.0);
            if opening_balance != 0.0 {
                initial_value += opening_balance;
                initial_touched = true;
                add_line_value(&mut initial_balance, *account_id, opening_balance)?;
            }
            if ending_balance != 0.0 {
                ending_value += ending_balance;
                ending_touched = true;
                add_line_value(&mut ending_stock, *account_id, ending_balance)?;
            }
        }
        if initial_touched {
            initial_balance.insert("value".to_string(), Value::Float(initial_value));
        }
        if ending_touched {
            ending_stock.insert("value".to_string(), Value::Float(ending_value));
        }

        let mut report_data = Object::new();
        report_data.insert("company_id".to_string(), id_or_false(&company)?);
        let currency = company.recs("currency_id").await?;
        report_data.insert("currency_id".to_string(), id_or_false(&currency)?);
        report_data.insert(
            "company_inventory_valuation".to_string(),
            company.get("inventory_valuation").await?,
        );
        report_data.insert("ending_stock".to_string(), Value::Object(ending_stock));
        report_data.insert("initial_balance".to_string(), Value::Object(initial_balance));

        // accrual, pending_cogs_vals = self._format_accrual_data(
        //     company._get_accrual_data(date=date, post=False))
        let accrual_data_by_type = ret_value(
            company.call("_get_accrual_data", &[], &vals! {"date": date.clone(), "post": false}).await?,
            "res.company._get_accrual_data",
        )?;
        let (accrual, pending_cogs_vals) = pair_items(
            &ret_value(
                recs.call("_format_accrual_data", &[accrual_data_by_type], &Object::new()).await?,
                "_format_accrual_data",
            )?,
            "_format_accrual_data",
        )?;
        let mut account_ids = valuation_account_ids.clone();
        if accrual.is_truthy() {
            // account_ids.update(self._get_line_account_ids(accrual['lines']))
            let accrual_lines = req_key(&accrual, "lines")?.clone();
            let line_account_ids = ret_value(
                recs.call("_get_line_account_ids", &[accrual_lines], &Object::new()).await?,
                "_get_line_account_ids",
            )?;
            for id in line_account_ids.as_slice().unwrap_or(&[]) {
                if let Some(id) = id.as_i64() {
                    account_ids.insert(id);
                }
            }
            report_data.insert("accrual".to_string(), accrual);
        }

        // initial_aml_vals_list = self._get_extra_stock_valuation_aml_vals(date)
        // initial_aml_vals_list += pending_cogs_vals
        let mut initial_aml_vals_list = ret_value(
            recs.call("_get_extra_stock_valuation_aml_vals", &[date.clone()], &Object::new()).await?,
            "_get_extra_stock_valuation_aml_vals",
        )?
        .as_slice()
        .map(<[Value]>::to_vec)
        .unwrap_or_default();
        initial_aml_vals_list.extend(
            pending_cogs_vals
                .as_slice()
                .map(<[Value]>::to_vec)
                .unwrap_or_default(),
        );

        let mut stock_variation = vals!({
            "label": "Stock Variation",
            "value": 0,
            "lines": v!([]),
        });
        // stock_valuation_account_vals = company.with_context(
        //     inventory_data=inventory_data)._get_stock_valuation_account_vals(
        //     date, initial_aml_vals_list)
        let stock_valuation_account_vals = ret_value(
            company
                .with_context(vals! {"inventory_data": inventory_value.clone()})
                .call(
                    "_get_stock_valuation_account_vals",
                    &[date.clone(), Value::from_vec(initial_aml_vals_list)],
                    &Object::new(),
                )
                .await?,
            "res.company._get_stock_valuation_account_vals",
        )?;
        let stock_vals = stock_valuation_account_vals
            .as_slice()
            .map(<[Value]>::to_vec)
            .unwrap_or_default();
        // stock_variation["value"] = sum(vals["balance"] for vals in ... if
        //     vals["account_id"] in valuation_account_ids)
        let mut variation_value = 0.0f64;
        let mut variation_touched = false;
        for vals in &stock_vals {
            let account_id = i64_of(req_key(vals, "account_id")?, "account_id")?;
            if !valuation_account_ids.contains(&account_id) {
                continue;
            }
            variation_value += f64_of(req_key(vals, "balance")?, "balance")?;
            variation_touched = true;
        }
        if variation_touched {
            stock_variation.insert("value".to_string(), Value::Float(variation_value));
        }
        // stock_variation["lines"] = self._get_balance_lines_by_account(...)
        let variation_lines = ret_value(
            recs.call("_get_balance_lines_by_account", &[Value::from_vec(stock_vals)], &Object::new())
                .await?,
            "_get_balance_lines_by_account",
        )?;
        // account_ids.update([line['account_id'] for line in stock_variation['lines']])
        for line in variation_lines.as_slice().unwrap_or(&[]) {
            let account_id = i64_of(req_key(line, "account_id")?, "account_id")?;
            account_ids.insert(account_id);
        }
        stock_variation.insert("lines".to_string(), variation_lines);

        // accounts_read_data = self.env['account.account'].search_read(
        //     [('id', 'in', account_ids)], ['id', 'name', 'code', 'display_name'])
        let accounts_domain = Value::from_vec([Value::from_vec([
            v!("id"),
            v!("in"),
            Value::from_vec(account_ids.iter().map(|id| Value::Int(*id)).collect::<Vec<_>>()),
        ])]);
        let accounts_read_data = recs
            .model("account.account")
            .search_read(
                Some(&accounts_domain),
                Some(vec![
                    "id".to_string(),
                    "name".to_string(),
                    "code".to_string(),
                    "display_name".to_string(),
                ]),
                0,
                None,
                None,
                Object::new(),
            )
            .await?;
        // report_data.update(accounts_by_id={acc_data['id']: acc_data ...},
        //                    stock_variation=stock_variation) — the port keys
        // the object by the id (an object key is a string)
        let mut accounts_by_id = Object::new();
        for acc_data in accounts_read_data.as_slice().unwrap_or(&[]) {
            let id = i64_of(req_key(acc_data, "id")?, "id")?;
            accounts_by_id.insert(id.to_string(), acc_data.clone());
        }
        report_data.insert("accounts_by_id".to_string(), Value::Object(accounts_by_id));
        report_data.insert("stock_variation".to_string(), Value::Object(stock_variation));
        Ok(Ret::Value(Value::Object(report_data)))
    }
}

odoo_orm::method! {
    /// `_get_balance_lines_by_account(self, vals_list)`
    /// (account_stock_valuation_report.py:97): `vals_list` ({'account_id',
    /// 'balance'} dicts) folded into one debit/credit line per account.
    pub async fn _get_balance_lines_by_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Value = p.get("vals_list", Value::Array(Vec::new()))?;
        p.done()?;
        Ok(Ret::Value(balance_lines_by_account(&vals_list)?))
    }
}

/// The body of [`_get_balance_lines_by_account`].
pub(crate) fn balance_lines_by_account(vals_list: &Value) -> OdooResult<Value> {
    // lines_by_account_id = defaultdict(float), in insertion order
    let mut amounts: Vec<(i64, f64)> = Vec::new();
    for vals in vals_list.as_slice().unwrap_or(&[]) {
        let account_id = i64_of(req_key(vals, "account_id")?, "account_id")?;
        let balance = f64_of(req_key(vals, "balance")?, "balance")?;
        amount_entry_add(&mut amounts, account_id, balance);
    }
    Ok(Value::from_vec(amounts.into_iter().map(|(account_id, balance)| {
        Value::Object(line_vals(Value::Int(account_id), &Value::Float(balance)))
    }).collect::<Vec<_>>()))
}

odoo_orm::method! {
    /// `_get_line_account_ids(self, lines)`
    /// (account_stock_valuation_report.py:108): Account ids referenced
    /// anywhere in `lines`, including nested sublines (a line's 'lines' key),
    /// so `accounts_by_id` covers them for display.
    pub async fn _get_line_account_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let lines: Value = p.get("lines", Value::Array(Vec::new()))?;
        p.done()?;
        Ok(Ret::Value(line_account_ids(&lines)))
    }
}

/// The body of [`_get_line_account_ids`]: the ids in first-seen order
/// (Python returns a set, of arbitrary order).
pub(crate) fn line_account_ids(lines: &Value) -> Value {
    let mut account_ids: Vec<Value> = Vec::new();
    for line in lines.as_slice().unwrap_or(&[]) {
        let Some(line) = line.as_object() else { continue };
        // `if line.get('account_id'): account_ids.add(line['account_id'])`
        if let Some(account_id) = line.get("account_id").filter(|id| id.is_truthy()) {
            if !account_ids.contains(account_id) {
                account_ids.push(account_id.clone());
            }
        }
        // `if line.get('lines'): account_ids.update(...)`
        if let Some(sublines) = line.get("lines").filter(|lines| lines.is_truthy()) {
            for id in line_account_ids(sublines).as_slice().unwrap_or(&[]) {
                if !account_ids.contains(id) {
                    account_ids.push(id.clone());
                }
            }
        }
    }
    Value::from_vec(account_ids)
}

odoo_orm::method! {
    /// `_get_extra_stock_valuation_aml_vals(self, date)`
    /// (account_stock_valuation_report.py:119): Extra debit/credit vals
    /// already accounted for elsewhere, to subtract when computing the stock
    /// variation so it isn't double-counted (e.g. location-to-location
    /// reclassification entries).
    pub async fn _get_extra_stock_valuation_aml_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _date: Value = p.get("date", Value::Bool(false))?;
        p.done()?;
        Ok(Ret::Value(Value::Array(Vec::new())))
    }
}

odoo_orm::method! {
    /// `_format_accrual_data(self, accrual_data_by_type)`
    /// (account_stock_valuation_report.py:126): Format
    /// `res.company._get_accrual_data`'s preview output for display.
    ///
    /// :return: (accrual display data or False, pending_cogs_vals)
    pub async fn _format_accrual_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let accrual_data_by_type: Value = p.get("accrual_data_by_type", Value::Object(Object::new()))?;
        p.done()?;
        let company = recs.env().company().await?;
        // `company.currency_id`, the rounding of `_amount_by_account`
        let currency = company.recs("currency_id").await?;
        // accrual_labels (the `self.env._(...)` calls keep the English texts)
        let accrual_labels: &[(&str, &str)] = &[
            ("bill_to_receive", "Bills to Receive"),
            ("billed_not_received", "Billed Not Received"),
            ("invoice_to_be_issued", "Invoices to be Issued"),
            ("invoiced_not_delivered", "Invoiced Not Delivered"),
            ("inventory_valuation", "Inventory Valuation"),
        ];
        let label_of = |accrual_type: &str| -> OdooResult<&'static str> {
            accrual_labels
                .iter()
                .find(|(key, _)| *key == accrual_type)
                .map(|(_, label)| *label)
                .ok_or_else(|| OdooError::internal(format!("KeyError: {accrual_type:?}")))
        };

        let mut accrual_lines: Vec<Value> = Vec::new();
        let mut pending_cogs_vals: Vec<Value> = Vec::new();
        // inventory_amount_by_account = defaultdict(float), keyed by account
        let mut inventory_amounts: Vec<(i64, f64)> = Vec::new();

        for (accrual_type, entry) in accrual_data_by_type.as_object().map(|o| o.clone()).unwrap_or_default() {
            // pending_cogs_vals += entry['cogs_vals']
            pending_cogs_vals.extend(
                entry.get("cogs_vals").and_then(Value::as_slice).map(<[Value]>::to_vec).unwrap_or_default(),
            );

            // for account, amount in _amount_by_account(entry['inventory_vals']).items()
            let inventory_vals = entry.get("inventory_vals").and_then(Value::as_slice).map(<[Value]>::to_vec).unwrap_or_default();
            for (account_id, amount) in amount_by_account(&currency, &inventory_vals).await? {
                amount_entry_add(&mut inventory_amounts, account_id, amount);
            }

            let type_amounts = amount_by_account(
                &currency,
                &entry.get("accrual_vals").and_then(Value::as_slice).map(<[Value]>::to_vec).unwrap_or_default(),
            )
            .await?;
            // `if not type_valuation_amount_by_account: continue`
            if type_amounts.is_empty() {
                continue;
            }
            accrual_lines.push(Value::Object(
                accrual_section_line(recs, label_of(&accrual_type)?, &type_amounts, Some(&accrual_type)).await?,
            ));
        }

        // `if inventory_amount_by_account:`
        if !inventory_amounts.is_empty() {
            accrual_lines.push(Value::Object(
                accrual_section_line(recs, "Inventory Valuation", &inventory_amounts, None).await?,
            ));
        }

        // `if not accrual_data['lines']: return False, pending_cogs_vals`
        if accrual_lines.is_empty() {
            return Ok(Ret::Value(Value::from_vec([
                Value::Bool(false),
                Value::from_vec(pending_cogs_vals),
            ])));
        }
        let mut accrual_data = vals!({
            "label": "Accruals",
            "value": 0,
            "lines": v!([]),
        });
        accrual_data.insert(
            "value".to_string(),
            Value::Float(inventory_amounts.iter().map(|(_, amount)| amount).sum()),
        );
        accrual_data.insert("lines".to_string(), Value::from_vec(accrual_lines));
        Ok(Ret::Value(Value::from_vec([
            Value::Object(accrual_data),
            Value::from_vec(pending_cogs_vals),
        ])))
    }
}

// ---------------------------------------------------------------------------
// The inner helpers of `_format_accrual_data`.
// ---------------------------------------------------------------------------

/// `_line_vals(display_name, account_id, value)`
/// (account_stock_valuation_report.py:140): a debit/credit line dict.
fn line_vals(account_id: Value, value: &Value) -> Object {
    let amount = value.to_f64().unwrap_or(0.0);
    vals!({
        // `display_name` is inserted by the caller (kept out of the closure
        // plumbing: see the call sites)
        "account_id": account_id,
        "debit": if amount > 0.0 { value.clone() } else { Value::Int(0) },
        "credit": if amount < 0.0 { Value::Float(-amount) } else { Value::Int(0) },
    })
}

/// `_line_vals(...)` with its `display_name` entry.
fn line_vals_named(display_name: Value, account_id: Value, value: &Value) -> Object {
    let mut vals = line_vals(account_id, value);
    vals.insert("display_name".to_string(), display_name);
    vals
}

/// `_amount_by_account(vals_list)` (account_stock_valuation_report.py:148):
/// the balances folded per account, skipping the zero (rounded) ones. The
/// Python dict keys by account recordsets; the port by account id, in
/// insertion order.
async fn amount_by_account(currency: &Records, vals_list: &[Value]) -> OdooResult<Vec<(i64, f64)>> {
    let mut amounts: Vec<(i64, f64)> = Vec::new();
    for vals in vals_list {
        let balance = f64_of(req_key(vals, "balance")?, "balance")?;
        // `if company.currency_id.is_zero(vals['balance']): continue`
        if currency_is_zero(currency, balance).await? {
            continue;
        }
        let account_id = i64_of(req_key(vals, "account_id")?, "account_id")?;
        amount_entry_add(&mut amounts, account_id, balance);
    }
    Ok(amounts)
}

/// `_accrual_section_line(label, amount_by_account, accrual_type=False)`
/// (account_stock_valuation_report.py:157).
async fn accrual_section_line(
    recs: &Records,
    label: &str,
    amounts: &[(i64, f64)],
    accrual_type: Option<&str>,
) -> OdooResult<Object> {
    // total = sum(amount_by_account.values()) if len(amount_by_account) > 1 else 0
    let total = if amounts.len() > 1 {
        Value::Float(amounts.iter().map(|(_, amount)| amount).sum())
    } else {
        Value::Int(0)
    };
    let mut type_line = line_vals_named(Value::from(label), Value::Bool(false), &total);
    // type_line['lines'] = [_line_vals(account.display_name, account.id, amount)
    //                       for account, amount in amount_by_account.items()]
    let mut sub_lines = Vec::with_capacity(amounts.len());
    for (account_id, amount) in amounts {
        let account = recs.model("account.account").browse(vec![Id::Db(*account_id)]);
        let display_name = account.get("display_name").await?;
        sub_lines.push(Value::Object(line_vals_named(
            display_name,
            Value::Int(*account_id),
            &Value::Float(*amount),
        )));
    }
    type_line.insert("lines".to_string(), Value::from_vec(sub_lines));
    if let Some(accrual_type) = accrual_type {
        type_line.insert("accrual_type".to_string(), Value::from(accrual_type));
    }
    Ok(type_line)
}

// ---------------------------------------------------------------------------
// The small helpers of the module.
// ---------------------------------------------------------------------------

/// The account → value object the company methods return (keys are account
/// id strings), read back as an ordered (id, value) list — Python's dict
/// keyed by account records.
fn account_value_pairs(value: &Value, what: &str) -> OdooResult<Vec<(i64, f64)>> {
    let object = value.as_object().ok_or_else(|| {
        OdooError::internal(format!("{what} did not return an object keyed by account"))
    })?;
    let mut pairs = Vec::with_capacity(object.len());
    for (key, value) in object {
        let id = key.parse::<i64>().map_err(|_| {
            OdooError::internal(format!("{what}: account key {key:?} is not an id"))
        })?;
        let amount = f64_of(value, &format!("{what}: value of account {key}"))?;
        pairs.push((id, amount));
    }
    Ok(pairs)
}

/// The value of an account in an id → amount list.
fn amount_of(amounts: &[(i64, f64)], account_id: i64) -> Option<f64> {
    amounts
        .iter()
        .find(|(id, _)| *id == account_id)
        .map(|(_, amount)| *amount)
}

/// An `initial_balance` / `ending_stock` section dict with its empty
/// `lines_by_account_id` defaultdict.
fn report_section(label: &str) -> Object {
    vals!({
        "label": label,
        "value": 0,
        "lines_by_account_id": v!({}),
    })
}

/// `section['lines_by_account_id'][account.id]['value'] += value` on the
/// object form (the port keys the defaultdict by the account id).
fn add_line_value(section: &mut Object, account_id: i64, value: f64) -> OdooResult<()> {
    let lines = section
        .get_mut("lines_by_account_id")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| OdooError::internal("the section has no lines_by_account_id dict"))?;
    let entry = lines.entry(account_id.to_string()).or_insert_with(|| v!({"value": 0}));
    let current = f64_of(entry.get("value").unwrap_or(&Value::Int(0)), "value")?;
    entry.insert("value".to_string(), Value::Float(current + value));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::test_fixture;
    use super::*;

    /// The class shape: the seven methods, `get_report_values` as a model
    /// method.
    #[test]
    fn test_meta_and_methods() {
        let report = StockValuationReport;
        assert_eq!(report.module(), "account");
        let meta = report.meta();
        assert_eq!(meta.name.as_deref(), Some("account.stock.valuation.report"));
        assert_eq!(meta.description.as_deref(), Some("Stock Valuation"));
        assert!(meta.abstract_);
        assert!(report.fields().is_empty());
        let methods = report.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "get_report_values",
                "_normalize_report_date",
                "_get_report_data",
                "_get_balance_lines_by_account",
                "_get_line_account_ids",
                "_get_extra_stock_valuation_aml_vals",
                "_format_accrual_data",
            ]
        );
        let flags_of = |name: &str| {
            methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap()
        };
        assert!(flags_of("get_report_values").model);
        assert!(!flags_of("_get_report_data").model);
    }

    /// `_normalize_report_date` (account_stock_valuation_report.py:17): a
    /// string parses to a date, today collapses to False, falsy stays falsy.
    #[test]
    fn test_normalize_report_date() {
        let recs = test_fixture::report_recs();
        // a string date parses and is kept
        let kept = test_fixture::block_on(async {
            ret_value(recs.call("_normalize_report_date", &[v!("2024-01-15")], &Object::new()).await?, "_x")
        })
        .expect("a date");
        assert_eq!(kept, Value::Date(chrono::NaiveDate::from_ymd_opt(2024, 1, 15).unwrap()));
        // `fields.Date.context_today(self)` collapses to False
        let today = test_fixture::block_on(async {
            odoo_orm::fields_temporal::date_context_today(&recs, None).await
        })
        .expect("today");
        let collapsed = test_fixture::block_on(async {
            ret_value(recs.call("_normalize_report_date", &[Value::Date(today)], &Object::new()).await?, "_x")
        })
        .expect("False");
        assert_eq!(collapsed, v!(false));
        // an invalid string is the Python ValueError
        let err = test_fixture::block_on(async {
            recs.call("_normalize_report_date", &[v!("not a date")], &Object::new()).await
        })
        .expect_err("a ValueError");
        assert!(err.to_string().contains("does not match format"), "{err}");
    }

    /// `_get_balance_lines_by_account` (account_stock_valuation_report.py:97):
    /// the balances folded per account into debit/credit lines.
    #[test]
    fn test_get_balance_lines_by_account() {
        let recs = test_fixture::report_recs();
        let lines = test_fixture::block_on(async {
            ret_value(
                recs.call(
                    "_get_balance_lines_by_account",
                    &[v!([
                        v!({"account_id": 1, "balance": 25.0}),
                        v!({"account_id": 2, "balance": -10.0}),
                        v!({"account_id": 1, "balance": 5.0}),
                        v!({"account_id": 3, "balance": 0.0}),
                    ])],
                    &Object::new(),
                )
                .await?,
                "_x",
            )
        })
        .expect("the lines");
        let items = lines.as_slice().expect("a list of lines");
        assert_eq!(items.len(), 3);
        assert_eq!(
            items[0],
            v!({"account_id": 1, "debit": 30.0, "credit": 0}),
        );
        assert_eq!(
            items[1],
            v!({"account_id": 2, "debit": 0, "credit": 10.0}),
        );
        assert_eq!(
            items[2],
            v!({"account_id": 3, "debit": 0, "credit": 0}),
        );
    }

    /// `_get_line_account_ids` (account_stock_valuation_report.py:108): the
    /// nested sublines are walked, falsy account ids skipped.
    #[test]
    fn test_get_line_account_ids() {
        let recs = test_fixture::report_recs();
        let ids = test_fixture::block_on(async {
            ret_value(
                recs.call(
                    "_get_line_account_ids",
                    &[v!([
                        v!({"account_id": 7, "lines": v!([v!({"account_id": 8})])}),
                        v!({"account_id": 7}),
                        v!({"account_id": false}),
                        v!({"account_id": 9, "lines": v!([])}),
                    ])],
                    &Object::new(),
                )
                .await?,
                "_x",
            )
        })
        .expect("the ids");
        assert_eq!(ids, v!([7, 8, 9]));
    }

    /// `_format_accrual_data` (account_stock_valuation_report.py:126): the
    /// section lines, the pending cogs vals and the inventory valuation
    /// summary.
    #[test]
    fn test_format_accrual_data() {
        let recs = test_fixture::report_recs();
        // the company currency the `is_zero` checks run on
        test_fixture::cached("res.company", 1, vals! {"currency_id": v!(1)});
        test_fixture::cached("account.account", 42, vals! {"display_name": "Stock Input"});
        test_fixture::cached("account.account", 43, vals! {"display_name": "Stock Output"});
        let accrual_data_by_type = v!({
            "bill_to_receive": v!({
                "move": false,
                "cogs_vals": v!([
                    v!({"account_id": 42, "balance": 100.0}),
                    v!({"account_id": 43, "balance": -100.0}),
                ]),
                "inventory_vals": v!([v!({"account_id": 42, "balance": 100.0})]),
                "accrual_vals": v!([v!({"account_id": 43, "balance": -100.0})]),
            }),
            "billed_not_received": v!({
                "move": false,
                "cogs_vals": v!([]),
                "inventory_vals": v!([v!({"account_id": 42, "balance": 0.0})]),
                "accrual_vals": v!([]),
            }),
        });
        let pair = test_fixture::block_on(async {
            ret_value(
                recs.call("_format_accrual_data", &[accrual_data_by_type], &Object::new()).await?,
                "_x",
            )
        })
        .expect("the pair");
        let (accrual, pending_cogs_vals) =
            pair_items(&pair, "_format_accrual_data").expect("a pair");
        // pending_cogs_vals: the cogs_vals of both sections
        assert_eq!(
            pending_cogs_vals.as_slice().expect("a list"),
            v!([
                v!({"account_id": 42, "balance": 100.0}),
                v!({"account_id": 43, "balance": -100.0}),
            ])
            .as_slice()
            .expect("a list"),
        );
        let accrual = accrual.as_object().expect("the accrual data dict");
        assert_eq!(accrual.get("label"), Some(&v!("Accruals")));
        // value = sum(inventory_amount_by_account.values()) = 100.0
        assert_eq!(accrual.get("value"), Some(&Value::Float(100.0)));
        let lines = accrual.get("lines").and_then(Value::as_slice).expect("the lines");
        assert_eq!(lines.len(), 2);
        // the bill_to_receive section line — its label is the display_name
        // of the type line (`_line_vals(label, False, total)`)
        assert_eq!(lines[0].get("display_name"), Some(&v!("Bills to Receive")));
        assert_eq!(lines[0].get("accrual_type"), Some(&v!("bill_to_receive")));
        // total = 0 when the section has a single account
        assert_eq!(lines[0].get("debit"), Some(&v!(0)));
        assert_eq!(lines[0].get("credit"), Some(&v!(0)));
        let sub_lines = lines[0].get("lines").and_then(Value::as_slice).expect("the sublines");
        assert_eq!(
            sub_lines[0],
            v!({"display_name": "Stock Output", "account_id": 43, "debit": 0, "credit": 100.0}),
        );
        // the inventory_valuation section (skipping the zero balance of the
        // second section)
        assert_eq!(lines[1].get("display_name"), Some(&v!("Inventory Valuation")));
        assert!(!lines[1].contains_key("accrual_type"));
        let sub_lines = lines[1].get("lines").and_then(Value::as_slice).expect("the sublines");
        assert_eq!(
            sub_lines[0],
            v!({"display_name": "Stock Input", "account_id": 42, "debit": 100.0, "credit": 0}),
        );
    }

    /// `_format_accrual_data` with nothing to accrue: `(False, pending)`.
    #[test]
    fn test_format_accrual_data_empty() {
        let recs = test_fixture::report_recs();
        test_fixture::cached("res.company", 1, vals! {"currency_id": v!(1)});
        let pair = test_fixture::block_on(async {
            ret_value(
                recs.call("_format_accrual_data", &[v!({})], &Object::new()).await?,
                "_x",
            )
        })
        .expect("the pair");
        let (accrual, pending_cogs_vals) =
            pair_items(&pair, "_format_accrual_data").expect("a pair");
        assert_eq!(accrual, v!(false));
        assert_eq!(pending_cogs_vals, v!([]));
    }

    /// `_get_extra_stock_valuation_aml_vals` (the account hook): an empty
    /// list of vals.
    #[test]
    fn test_get_extra_stock_valuation_aml_vals() {
        let recs = test_fixture::report_recs();
        let vals_list = test_fixture::block_on(async {
            ret_value(
                recs.call("_get_extra_stock_valuation_aml_vals", &[v!(false)], &Object::new()).await?,
                "_x",
            )
        })
        .expect("the vals");
        assert_eq!(vals_list, v!([]));
    }
}
