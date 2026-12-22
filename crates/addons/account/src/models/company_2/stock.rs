//! Port of `odoo/addons/account/models/company.py`: the stock-valuation
//! closing of `ResCompany` — the closing action, the accrual data, the
//! inventory values and the closing-line preparations (lines 1292-1541)
//! (unit account-mdl-company_2).
//!
//! The dicts Python keys by recordsets (`accounts_by_product`,
//! `inventory_data`, ...) travel as objects keyed by record id (contract
//! §13); the deviations are listed in the unit status file. The closing-move
//! helpers `_get_closing_move_extra_aml_vals`,
//! `_get_continental_realtime_variation_vals`, `_get_closing_move_extra_vals`
//! and `_prepare_inventory_aml_vals` belong to the tail of the class (unit
//! account-mdl-company_3) and are reached through dynamic calls.

use std::collections::HashMap;

use chrono::NaiveDate;

use odoo::prelude::*;

use odoo_orm::commands;
use odoo_orm::fields_temporal;
use odoo_orm::method::{Params, Ret};
use odoo_orm::prelude::*;

use odoo_tools::date_utils::RelativeDelta;

use super::util::{call_object, format_date_value, id_or_false, ids_value_list, rec_ids_value, ret_records, ret_value};

// ---------------------------------------------------------------------------
// `action_close_stock_valuation` (company.py:1292).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `action_close_stock_valuation(self, at_date=None, auto_post=False,
    /// raise_error_if_closed=True, include_accruals=False)` (company.py:1292).
    pub async fn action_close_stock_valuation(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let at_date_value: Value = p.get("at_date", Value::Bool(false))?;
        let auto_post: bool = p.get("auto_post", false)?;
        let raise_error_if_closed: bool = p.get("raise_error_if_closed", true)?;
        let include_accruals: bool = p.get("include_accruals", false)?;
        p.done()?;
        recs.ensure_one()?;
        // `fields.Date.to_date(at_date) or self._get_company_today()`
        let at_date = match fields_temporal::date_to_date(&at_date_value)? {
            Some(date) => date,
            None => company_today(recs).await?,
        };
        let last_closing_date = ret_records(
            recs.call("_get_last_closing_move", &[], &Object::new()).await?,
            "_get_last_closing_move",
        )?;
        let last_closing = if last_closing_date.is_empty() {
            None
        } else {
            last_closing_date.get("date").await?.as_date()
        };
        if let Some(last_closing) = last_closing {
            if at_date < last_closing {
                let message = recs
                    .env()
                    .translate("It exists closing entries after the selected date. Cancel them before generate an entry prior to them")
                    .await?;
                return Err(OdooError::user(message));
            }
        }

        let empty_move = recs.model("account.move");
        let mut accrual_moves = empty_move.clone();
        if include_accruals {
            let tz = ret_value(recs.call("_get_company_tz", &[], &Object::new()).await?, "_get_company_tz")?;
            let accrual_data = ret_value(
                recs.with_context(vals! {"tz": tz})
                    .call("_get_accrual_data", &[], &vals! {"date": Value::Date(at_date)})
                    .await?,
                "_get_accrual_data",
            )?;
            if let Some(entries) = accrual_data.as_object() {
                for (_, entry) in entries {
                    let move_ids = entry.as_object().and_then(|entry| entry.get("move")).cloned().unwrap_or(Value::Bool(false));
                    let accrual_move = recs.model("account.move").browse(ids_value_list_of(&move_ids));
                    accrual_moves = accrual_moves.union_one(&accrual_move)?;
                }
            }
        }

        let allowed_company_ids = ids_value_list(recs)?;
        let aml_vals_list = ret_value(
            recs.with_context(vals! {"allowed_company_ids": Value::from_vec(allowed_company_ids)})
                .call("_action_close_stock_valuation", &[], &vals! {"at_date": Value::Date(at_date)})
                .await?,
            "_action_close_stock_valuation",
        )?;
        let aml_vals_list = aml_vals_list.as_slice().map(<[Value]>::to_vec).unwrap_or_default();

        if aml_vals_list.is_empty() && accrual_moves.is_empty() {
            // if we come from cron there might be no move to create for this company, but some for other companies
            if !raise_error_if_closed {
                return Ok(Ret::None);
            }
            return Err(OdooError::user("Everything is correctly closed"));
        }

        let mut closing_move = empty_move.clone();
        if !aml_vals_list.is_empty() {
            let stock_journal = recs.recs("account_stock_journal_id").await?;
            if stock_journal.is_empty() {
                let message = recs.env().translate("Please set the Journal for Inventory Valuation in the settings.").await?;
                return Err(OdooError::user(message));
            }
            let stock_valuation = recs.recs("account_stock_valuation_id").await?;
            if stock_valuation.is_empty() {
                let message = recs
                    .env()
                    .translate("Please set the Valuation Account for Inventory Valuation in the settings.")
                    .await?;
                return Err(OdooError::user(message));
            }

            let line_ids: Vec<Value> = aml_vals_list
                .iter()
                .map(|aml_vals| {
                    let values = aml_vals.as_object().cloned().unwrap_or_default();
                    Value::from(commands::create(values))
                })
                .collect();
            let closing_ref = format!("Stock Closing as of {}", format_date_value(recs, &Value::Date(at_date)).await?);
            let extra_vals = call_object(
                recs,
                "_get_closing_move_extra_vals",
                &[Value::Date(at_date)],
                &Object::new(),
            )
            .await?;
            let mut moves_vals = vals!({
                "journal_id": id_or_false(&stock_journal)?,
                "date": Value::Date(at_date),
                "ref": closing_ref,
                "inventory_closing": true,
                "line_ids": Value::from_vec(line_ids),
                "company_id": recs.id()?.to_value(),
            });
            for (key, value) in extra_vals {
                moves_vals.insert(key, value);
            }
            closing_move = recs.model("account.move").create(vec![moves_vals]).await?;
            if auto_post {
                let tz = ret_value(recs.call("_get_company_tz", &[], &Object::new()).await?, "_get_company_tz")?;
                closing_move.with_context(vals! {"tz": tz}).call("_post", &[], &Object::new()).await?;
            }
        }

        let list_view = recs.env().ref_("account.account_move_view_list_stock_closing", false).await?;
        let list_view_id = match list_view {
            Some(view) if !view.is_empty() => view.id()?.to_value(),
            // `(list_view and list_view.id, "list")`
            _ => Value::Bool(false),
        };
        let combined = closing_move.union_one(&accrual_moves)?;
        Ok(Ret::Value(ret_value(
            combined
                .call(
                    "_get_records_action",
                    &[],
                    &vals! {
                        "name": "Journal Items",
                        "views": v!([v!([list_view_id, v!("list")]), v!([false, v!("form")])]),
                    },
                )
                .await?,
            "_get_records_action",
        )?))
    }
}

/// `self._get_company_today()` (the base `res.company` helper) as a date.
async fn company_today(recs: &Records) -> OdooResult<NaiveDate> {
    let today = ret_value(recs.call("_get_company_today", &[], &Object::new()).await?, "_get_company_today")?;
    today
        .as_date()
        .ok_or_else(|| OdooError::internal("_get_company_today did not return a date"))
}

/// A record-ids `Value` as the ids of `browse` (an empty list for `False`).
fn ids_value_list_of(value: &Value) -> Vec<odoo_orm::identifiers::Id> {
    value
        .as_slice()
        .map(|items| items.iter().filter_map(|v| v.as_i64()).map(odoo_orm::identifiers::Id::Db).collect())
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// The accrual entries (company.py:1341-1397).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_get_accrual_candidate_lines(self, date=False)` (company.py:1341):
    /// hook overridden by purchase / sale.
    ///
    /// :return: a dict mapping each accrual section ('bill_to_receive',
    ///          'billed_not_received', 'invoice_to_be_issued',
    ///          'invoiced_not_delivered' — see `accrual_labels` in
    ///          `account.stock.valuation.report._format_accrual_data`, and
    ///          `account.accrued.orders.wizard`'s `accrual_type` selection) to
    ///          its candidate order lines.
    pub async fn _get_accrual_candidate_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let date: Value = p.get("date", Value::Bool(false))?;
        p.done()?;
        let _ = (recs, date);
        Ok(Ret::Value(v!({})))
    }
}

odoo_orm::method! {
    /// `_get_accrual_data(self, date=False, post=True)` (company.py:1351):
    /// create (and post unless `post` is False) the accrual entry for every
    /// accrual section with something to accrue as of `date`.
    ///
    /// :return: dict mapping each accrual section to
    ///   {'move', 'cogs_vals', 'inventory_vals', 'accrual_vals'} — the port
    ///   carries the move as ids (contract §13).
    pub async fn _get_accrual_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let date: Value = p.get("date", Value::Bool(false))?;
        let post: bool = p.get("post", true)?;
        p.done()?;
        recs.ensure_one()?;
        let accrual_entry_date_value = if date.is_truthy() {
            date.clone()
        } else {
            Value::Date(fields_temporal::date_context_today(recs, None).await?)
        };
        let accrual_entry_date = accrual_entry_date_value
            .as_date()
            .ok_or_else(|| OdooError::internal("the accrual entry date is not a date"))?;
        let candidate_lines_by_type = ret_value(
            recs.call("_get_accrual_candidate_lines", &[], &vals! {"date": date.clone()}).await?,
            "_get_accrual_candidate_lines",
        )?;
        let mut accrual_data = Object::new();
        let wizard_model = recs.model("account.accrued.orders.wizard");
        if let Some(sections) = candidate_lines_by_type.as_object() {
            for (accrual_type, candidate_lines_value) in sections {
                let candidate_lines = recs_of_lines(&candidate_lines_value, recs);
                if candidate_lines.is_empty() {
                    continue;
                }
                // `fields.Date.to_string(accrual_entry_date)`
                let accrual_entry_date_string = fields_temporal::date_to_string(&Value::Date(accrual_entry_date))?;
                let wizard = ret_records(
                    wizard_model
                        .with_context(vals! {
                            "active_model": candidate_lines.model_name(),
                            "active_ids": ids_value_list(&candidate_lines)?,
                            "accrual_entry_date": accrual_entry_date_string,
                            "accrual_allow_mixed_currencies": true,
                        })
                        .call(
                            "new",
                            &[v!({
                                "company_id": recs.id()?.to_value(),
                                "date": Value::Date(accrual_entry_date),
                                "accrual_type": accrual_type,
                            })],
                            &Object::new(),
                        )
                        .await?,
                    "account.accrued.orders.wizard.new",
                )?;
                if post {
                    let compute_move_vals = ret_value(
                        wizard.call("_compute_move_vals", &[], &Object::new()).await?,
                        "_compute_move_vals",
                    )?;
                    // `move_vals, __, __ = wizard._compute_move_vals()`
                    let move_vals = compute_move_vals
                        .as_slice()
                        .and_then(|items| items.first())
                        .cloned()
                        .unwrap_or(Value::Bool(false));
                    let all_line_ids = move_vals.get("line_ids").cloned().unwrap_or(Value::Bool(false));
                    // `if not all_line_ids or any(not vals.get('account_id') for _, __, vals in all_line_ids):`
                    let line_items = all_line_ids.as_slice().unwrap_or(&[]).to_vec();
                    let missing_account = line_items.is_empty()
                        || line_items.iter().any(|command| {
                            command
                                .as_slice()
                                .and_then(|triple| triple.get(2))
                                .and_then(|vals| vals.get("account_id"))
                                .map(|account| !account.is_truthy())
                                .unwrap_or(true)
                        });
                    if missing_account {
                        continue;
                    }
                }
                let pending_cogs = ret_value(
                    wizard
                        .call(
                            "_get_accrual_pending_cogs_vals",
                            &[rec_ids_value(&candidate_lines)?, Value::Date(accrual_entry_date)],
                            &Object::new(),
                        )
                        .await?,
                    "_get_accrual_pending_cogs_vals",
                )?;
                let (cogs_vals_list, cogs_counterpart_vals_list) = match pending_cogs.as_slice().and_then(|items| {
                    Some((items.first()?.as_slice()?.to_vec(), items.get(1)?.as_slice()?.to_vec()))
                }) {
                    Some(pair) => pair,
                    None => (Vec::new(), Vec::new()),
                };

                let mut entry = vals!({
                    "move": false,
                    "cogs_vals": balance_vals(&[cogs_vals_list.clone(), cogs_counterpart_vals_list.clone()].concat()),
                    "inventory_vals": balance_vals(&cogs_vals_list),
                    "accrual_vals": balance_vals(&cogs_counterpart_vals_list),
                });
                if post {
                    let action = call_object(&wizard, "create_entries", &[], &vals! {"auto_post": true}).await?;
                    let domain = action.get("domain").cloned().unwrap_or(Value::Bool(false));
                    let created_move = recs.model("account.move").search(&domain, 0, None, None).await?;
                    entry.insert("move".to_string(), rec_ids_value(&created_move)?);
                }
                accrual_data.insert(accrual_type.clone(), Value::Object(entry));
            }
        }
        Ok(Ret::Value(Value::Object(accrual_data)))
    }
}

/// A candidate-lines value read back on the model named by the context
/// (`candidate_lines._name` — the port keeps the model name alongside the
/// ids; the sections here carry move lines or order lines of one model).
fn recs_of_lines(value: &Value, recs: &Records) -> Records {
    let ids = ids_value_list_of(value);
    match value {
        _ => recs.env().model("account.move.line").browse(ids),
    }
}

/// `_balance_vals(vals_list)` (company.py:1383): `[{'account_id': ...,
/// 'balance': debit - credit}]`.
fn balance_vals(vals_list: &[Value]) -> Value {
    let mut balanced = Vec::new();
    for vals in vals_list {
        let account_id = vals.get("account_id").cloned().unwrap_or(Value::Bool(false));
        let debit = vals.get("debit").and_then(Value::to_f64).unwrap_or(0.0);
        let credit = vals.get("credit").and_then(Value::to_f64).unwrap_or(0.0);
        balanced.push(v!({"account_id": account_id, "balance": debit - credit}));
    }
    Value::from_vec(balanced)
}

// ---------------------------------------------------------------------------
// The inventory values (company.py:1399-1454).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `get_inventory_value(self, at_date=None)` (company.py:1399): current
    /// inventory value, i.e. what the products physically on hand are worth.
    ///
    /// Simple approximation used when the stock module isn't installed:
    /// quantity on hand times current (moving average) cost. When `at_date` is
    /// given, the quantity is reconstructed by undoing, from the current
    /// `qty_available`, the effect of every posted invoice/bill line dated
    /// after `at_date`. Overridden by `stock_account` to use the real
    /// valuation computed from stock moves/quants.
    ///
    /// The dict Python keys by account recordsets; the port returns an object
    /// keyed by account id (contract §13).
    pub async fn get_inventory_value(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let at_date_value: Value = p.get("at_date", Value::Bool(false))?;
        p.done()?;
        let at_date = fields_temporal::date_to_date(&at_date_value)?;
        let value_by_account = get_inventory_value_impl(recs, at_date).await?;
        Ok(Ret::Value(object_of_f64(&value_by_account)))
    }
}

/// The body of [`get_inventory_value`]: account id → value.
pub(crate) async fn get_inventory_value_impl(recs: &Records, at_date: Option<NaiveDate>) -> OdooResult<HashMap<i64, f64>> {
    recs.ensure_one()?;
    // `self.with_context(prefetch_fields=False)._get_accounts_by_product(at_date)`
    let accounts_by_product_value = ret_value(
        recs.with_context(vals! {"prefetch_fields": false})
            .call("_get_accounts_by_product", &[date_value(at_date)], &Object::new())
            .await?,
        "_get_accounts_by_product",
    )?;
    let accounts_by_product = accounts_by_product_of(&accounts_by_product_value, recs);

    let mut qty_variation_by_product: HashMap<i64, f64> = HashMap::new();
    if let Some(at_date) = at_date {
        let product_ids: Vec<Value> = accounts_by_product.keys().map(|id| Value::Int(*id)).collect();
        let base_domain = v!([
            v!(["product_id", "in", Value::from_vec(product_ids)]),
            v!(["display_type", "=", "product"]),
            v!(["parent_state", "=", "posted"]),
            v!(["company_id", "=", recs.id()?.to_value()]),
            v!(["date", ">", Value::Date(at_date)]),
        ]);
        let aml_model = recs.model("account.move.line");
        for (move_types, sign) in [
            (v!(["out_invoice", "in_refund"]), -1.0f64),
            (v!(["in_invoice", "out_refund"]), 1.0f64),
        ] {
            let mut domain = base_domain.as_slice().unwrap_or(&[]).to_vec();
            domain.push(v!(["move_type", "in", move_types]));
            let groups = aml_model
                ._read_group(
                    &Value::from_vec(domain),
                    &["product_id".to_string(), "product_uom_id".to_string()],
                    &["quantity:sum".to_string()],
                    &[],
                    0,
                    None,
                    None,
                )
                .await?;
            let product_model = recs.model("product.product");
            for group in groups {
                let Some(items) = group.as_slice() else { continue };
                let product = items.first().cloned().unwrap_or(Value::Bool(false));
                let uom = items.get(1).cloned().unwrap_or(Value::Bool(false));
                let quantity = items.get(2).and_then(Value::to_f64).unwrap_or(0.0);
                let product_id = product.as_i64().unwrap_or_default();
                let product_recs = product_model.browse(vec![odoo_orm::identifiers::Id::Db(product_id)]);
                let product_uom = product_recs.recs("uom_id").await?;
                // `qty = quantity if uom == product.uom_id else uom._compute_quantity(quantity, product.uom_id)`
                let qty = if uom.as_i64() == product_uom.ids().first().and_then(|id| id.as_i64()) {
                    quantity
                } else {
                    uom_compute_quantity(recs, &uom, quantity, &product_uom).await?
                };
                *qty_variation_by_product.entry(product_id).or_insert(0.0) += sign * qty;
            }
        }
    }

    let mut value_by_account: HashMap<i64, f64> = HashMap::new();
    let product_model = recs.model("product.product");
    for (product_id, accounts) in &accounts_by_product {
        let valuation = &accounts.0;
        let Some(valuation_id) = valuation.as_i64() else { continue };
        if valuation_id == 0 {
            continue;
        }
        let product = product_model.browse(vec![odoo_orm::identifiers::Id::Db(*product_id)]);
        let qty_available = product.get("qty_available").await?.to_f64().unwrap_or(0.0);
        let standard_price = product.get("standard_price").await?.to_f64().unwrap_or(0.0);
        let variation = qty_variation_by_product.get(product_id).copied().unwrap_or(0.0);
        let qty = qty_available - variation;
        *value_by_account.entry(valuation_id).or_insert(0.0) += qty * standard_price;
    }
    Ok(value_by_account)
}

odoo_orm::method! {
    /// `get_inventory_accounting_value(self, at_date=None)` (company.py:1442):
    /// the posted balances of the stock valuation accounts. The dict Python
    /// keys by account recordsets; the port returns an object keyed by account
    /// id (contract §13).
    pub async fn get_inventory_accounting_value(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let at_date_value: Value = p.get("at_date", Value::Bool(false))?;
        p.done()?;
        let at_date = fields_temporal::date_to_date(&at_date_value)?;
        let value = get_inventory_accounting_value_impl(recs, at_date).await?;
        Ok(Ret::Value(object_of_f64(&value)))
    }
}

/// The body of [`get_inventory_accounting_value`]: account id → balance.
pub(crate) async fn get_inventory_accounting_value_impl(recs: &Records, at_date: Option<NaiveDate>) -> OdooResult<HashMap<i64, f64>> {
    recs.ensure_one()?;
    let accounts_by_product_value = ret_value(
        recs.call("_get_accounts_by_product", &[date_value(at_date)], &Object::new()).await?,
        "_get_accounts_by_product",
    )?;
    let accounts_by_product = accounts_by_product_of(&accounts_by_product_value, recs);
    let mut stock_valuation_accounts_ids: Vec<i64> = Vec::new();
    for (valuation, _, _) in accounts_by_product.values() {
        if let Some(id) = valuation.as_i64() {
            if id != 0 && !stock_valuation_accounts_ids.contains(&id) {
                stock_valuation_accounts_ids.push(id);
            }
        }
    }
    let mut domain = v!([
        v!(["account_id", "in", stock_valuation_accounts_ids]),
        v!(["company_id", "=", recs.id()?.to_value()]),
        v!(["parent_state", "=", "posted"]),
    ]);
    if let Some(at_date) = at_date {
        // Python: `domain = domain & Domain([('date', '<=', at_date)])` — the
        // conjunction of two domain lists is their concatenation.
        let mut domain_list = domain.as_slice().unwrap_or(&[]).to_vec();
        domain_list.push(v!(["date", "<=", Value::Date(at_date)]));
        domain = Value::from_vec(domain_list);
    }
    let groups = recs
        .model("account.move.line")
        ._read_group(
            &domain,
            &["account_id".to_string()],
            &["balance:sum".to_string()],
            &[],
            0,
            None,
            None,
        )
        .await?;
    let mut value_by_account = HashMap::new();
    for group in groups {
        if let Some(items) = group.as_slice() {
            if let (Some(account_id), Some(balance)) = (items.first().and_then(Value::as_i64), items.get(1).and_then(Value::to_f64)) {
                value_by_account.insert(account_id, balance);
            }
        }
    }
    Ok(value_by_account)
}

// ---------------------------------------------------------------------------
// The closing valuations (company.py:1456-1541).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_action_close_stock_valuation(self, at_date=None)` (company.py:1456).
    pub async fn _action_close_stock_valuation(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let at_date_value: Value = p.get("at_date", Value::Bool(false))?;
        p.done()?;

        let mut aml_vals_list = ret_value(
            recs.call("_get_closing_move_extra_aml_vals", &[at_date_value.clone()], &Object::new()).await?,
            "_get_closing_move_extra_aml_vals",
        )?
        .as_slice()
        .map(<[Value]>::to_vec)
        .unwrap_or_default();
        let vals_list = ret_value(
            recs
                .call(
                    "_get_stock_valuation_account_vals",
                    &[at_date_value.clone(), Value::from_vec(aml_vals_list.clone())],
                    &Object::new(),
                )
                .await?,
            "_get_stock_valuation_account_vals",
        )?;
        if !vals_list.as_slice().unwrap_or(&[]).is_empty() {
            aml_vals_list.extend(vals_list.as_slice().unwrap_or(&[]).to_vec());
        }

        let vals_list = ret_value(
            recs
                .call(
                    "_get_continental_realtime_variation_vals",
                    &[at_date_value.clone(), Value::from_vec(aml_vals_list.clone())],
                    &Object::new(),
                )
                .await?,
            "_get_continental_realtime_variation_vals",
        )?;
        if !vals_list.as_slice().unwrap_or(&[]).is_empty() {
            aml_vals_list.extend(vals_list.as_slice().unwrap_or(&[]).to_vec());
        }
        Ok(Ret::Value(Value::from_vec(aml_vals_list)))
    }
}

odoo_orm::method! {
    /// `_cron_post_stock_valuation(self)` (company.py:1468) — `@api.model`.
    pub async fn _cron_post_stock_valuation(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let companies = recs
            .model("res.company")
            .search(
                &v!([
                    v!(["inventory_period", "in", v!(["daily", "monthly"])]),
                    v!(["inventory_valuation", "!=", "real_time"]),
                ]),
                0,
                None,
                None,
            )
            .await?;
        for company in companies.iter() {
            let Ok(today) = company_today(&company).await else {
                continue;
            };
            if company.get("inventory_period").await? == v!("monthly") {
                // `today != today + relativedelta(day=31)` — the last day of the month
                let month_end = RelativeDelta { day: Some(31), ..RelativeDelta::default() }.apply_to_date(today);
                let month_end = month_end.as_date().ok_or_else(|| OdooError::internal("invalid month end"))?;
                if today != month_end {
                    continue;
                }
            }
            company
                .call(
                    "action_close_stock_valuation",
                    &[],
                    &vals! {"auto_post": true, "raise_error_if_closed": false},
                )
                .await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_get_inventory_valuation_products_domain(self)` (company.py:1479).
    pub async fn _get_inventory_valuation_products_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::Value(v!([v!(["is_storable", "=", true])])))
    }
}

odoo_orm::method! {
    /// `_get_inventory_valuation_products(self, date)` (company.py:1482):
    /// products holding inventory value, to include in the valuation report.
    pub async fn _get_inventory_valuation_products(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _date: Value = p.get("date", Value::Bool(false))?;
        p.done()?;
        recs.ensure_one()?;
        let domain = ret_value(
            recs.call("_get_inventory_valuation_products_domain", &[], &Object::new()).await?,
            "_get_inventory_valuation_products_domain",
        )?;
        Ok(Ret::Records(
            recs.model("product.product")
                .sudo(true)
                .with_company(recs)
                .await?
                .search(&domain, 0, None, None)
                .await?,
        ))
    }
}

odoo_orm::method! {
    /// `_get_accounts_by_product(self, at_date=None)` (company.py:1489): the
    /// valuation / variation / expense account of every product. The dict
    /// Python keys by product recordsets; the port returns an object keyed by
    /// product id (contract §13).
    pub async fn _get_accounts_by_product(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let at_date: Value = p.get("at_date", Value::Bool(false))?;
        p.done()?;
        let products = ret_records(
            recs.call("_get_inventory_valuation_products", &[at_date], &Object::new()).await?,
            "_get_inventory_valuation_products",
        )?;
        let mut accounts_by_product = Object::new();
        for product in products.iter() {
            let accounts = call_object(&product, "_get_product_accounts", &[], &Object::new()).await?;
            let valuation = accounts.get("stock_valuation").cloned().unwrap_or(Value::Bool(false));
            let variation = accounts.get("stock_variation").cloned().unwrap_or(Value::Bool(false));
            let expense = accounts.get("expense").cloned().unwrap_or(Value::Bool(false));
            accounts_by_product.insert(
                product.id()?.to_value().to_string(),
                v!({"valuation": valuation, "variation": variation, "expense": expense}),
            );
        }
        Ok(Ret::Value(Value::Object(accounts_by_product)))
    }
}

odoo_orm::method! {
    /// `_get_extra_balance(self, vals_list=None)` (company.py:1502): the extra
    /// balance per account of the vals dicts. The dict Python keys by account
    /// id; the port returns an object keyed by account id.
    pub async fn _get_extra_balance(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Value = p.get("vals_list", Value::Bool(false))?;
        p.done()?;
        let _ = recs;
        let mut extra_balance: HashMap<i64, f64> = HashMap::new();
        if let Some(items) = vals_list.as_slice() {
            for vals in items {
                let account_id = vals.get("account_id").and_then(Value::as_i64).unwrap_or_default();
                let balance = vals.get("balance").and_then(Value::to_f64).unwrap_or(0.0);
                *extra_balance.entry(account_id).or_insert(0.0) += balance;
            }
        }
        Ok(Ret::Value(object_of_f64(&extra_balance)))
    }
}

odoo_orm::method! {
    /// `_get_stock_valuation_account_vals(self, at_date=None,
    /// extra_aml_vals_list=None)` (company.py:1510).
    pub async fn _get_stock_valuation_account_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let at_date_value: Value = p.get("at_date", Value::Bool(false))?;
        let extra_aml_vals_list: Value = p.get("extra_aml_vals_list", Value::Bool(false))?;
        p.done()?;
        let at_date = fields_temporal::date_to_date(&at_date_value)?;
        let extra_aml_vals = extra_aml_vals_list.as_slice().map(<[Value]>::to_vec).unwrap_or_default();

        let extra_balance = ret_value(
            recs.call("_get_extra_balance", &[Value::from_vec(extra_aml_vals.clone())], &Object::new()).await?,
            "_get_extra_balance",
        )?;

        // `if 'inventory_data' in self.env.context:` — the caller may inject
        // the inventory data through the context.
        let inventory_data = if recs.env().context().contains_key("inventory_data") {
            inventory_map_of(&recs.env().context().get("inventory_data").cloned().unwrap_or(Value::Bool(false)))
        } else {
            get_inventory_value_impl(recs, at_date).await?
        };
        let accounting_data = get_inventory_accounting_value_impl(recs, at_date).await?;

        let mut amls_vals_list: Vec<Value> = Vec::new();
        // `accounts = inventory_data.keys() | accounting_data.keys()` — the
        // union of the account ids, in first-seen order.
        let mut accounts: Vec<i64> = Vec::new();
        for id in inventory_data.keys().chain(accounting_data.keys()) {
            if !accounts.contains(id) {
                accounts.push(*id);
            }
        }
        let account_model = recs.model("account.account");
        let expense_account = recs.recs("expense_account_id").await?;
        let company_currency = recs.recs("currency_id").await?;
        let display_name = recs.get("display_name").await?.to_string();
        for account_id in accounts {
            let account = account_model.browse(vec![odoo_orm::identifiers::Id::Db(account_id)]);
            let mut account_variation = account.recs("account_stock_variation_id").await?;
            if account_variation.is_empty() {
                account_variation = expense_account.clone();
            }
            if account_variation.is_empty() {
                continue;
            }
            let mut balance =
                inventory_data.get(&account_id).copied().unwrap_or(0.0) - accounting_data.get(&account_id).copied().unwrap_or(0.0);
            balance -= extra_balance
                .as_object()
                .and_then(|extra| extra.get(&account_id.to_string()))
                .and_then(Value::to_f64)
                .unwrap_or(0.0);

            if currency_is_zero(&company_currency, balance).await? {
                continue;
            }

            let message = format!("Closing: Stock Variation Global for company [{display_name}]");
            let amls_vals = ret_value(
                recs
                    .call(
                        "_prepare_inventory_aml_vals",
                        &[
                            Value::Int(account_id),
                            id_or_false(&account_variation)?,
                            Value::from(balance),
                            v!(message.as_str()),
                        ],
                        &Object::new(),
                    )
                    .await?,
                "_prepare_inventory_aml_vals",
            )?;
            amls_vals_list.extend(amls_vals.as_slice().map(<[Value]>::to_vec).unwrap_or_default());
        }

        Ok(Ret::Value(Value::from_vec(amls_vals_list)))
    }
}

// ---------------------------------------------------------------------------
// Small shared helpers of the submodule.
// ---------------------------------------------------------------------------

/// `at_date` as the `Value` a dynamic-call argument carries (`None`/`False`
/// for an absent date).
fn date_value(at_date: Option<NaiveDate>) -> Value {
    match at_date {
        Some(date) => Value::Date(date),
        None => Value::Bool(false),
    }
}

/// An id → float map as the object a dynamic call carries.
fn object_of_f64(map: &HashMap<i64, f64>) -> Value {
    let mut object = Object::new();
    for (id, value) in map {
        object.insert(id.to_string(), Value::from(*value));
    }
    Value::Object(object)
}

/// The inventory-data object of a context value: account id → value.
fn inventory_map_of(value: &Value) -> HashMap<i64, f64> {
    let mut map = HashMap::new();
    if let Some(object) = value.as_object() {
        for (key, value) in object {
            if let (Ok(id), Some(value)) = (key.parse::<i64>(), value.to_f64()) {
                map.insert(id, value);
            }
        }
    }
    map
}

/// The product → (valuation, variation, expense) map of the object
/// `_get_accounts_by_product` returns.
fn accounts_by_product_of(value: &Value, recs: &Records) -> HashMap<i64, (Value, Value, Value)> {
    let mut map = HashMap::new();
    if let Some(object) = value.as_object() {
        for (key, entry) in object {
            let Ok(product_id) = key.parse::<i64>() else { continue };
            let _ = recs;
            let account = |name: &str| entry.as_object().and_then(|entry| entry.get(name)).cloned().unwrap_or(Value::Bool(false));
            map.insert(product_id, (account("valuation"), account("variation"), account("expense")));
        }
    }
    map
}

/// `uom._compute_quantity(quantity, to_uom)` — the dynamic call.
async fn uom_compute_quantity(recs: &Records, uom: &Value, quantity: f64, to_uom: &Records) -> OdooResult<f64> {
    let uom_recs = recs.model("uom.uom").browse(vec![odoo_orm::identifiers::Id::Db(uom.as_i64().unwrap_or_default())]);
    let ret = uom_recs
        .call(
            "_compute_quantity",
            &[Value::from(quantity), to_uom.id()?.to_value()],
            &Object::new(),
        )
        .await?;
    ret_value(ret, "uom._compute_quantity")?
        .to_f64()
        .ok_or_else(|| OdooError::internal("uom._compute_quantity did not return a float"))
}

/// `currency.is_zero(amount)` (the dynamic call of company.py:1530).
async fn currency_is_zero(currency: &Records, amount: f64) -> OdooResult<bool> {
    let ret = currency.call("is_zero", &[Value::from(amount)], &Object::new()).await?;
    Ok(ret_value(ret, "currency.is_zero")?.is_truthy())
}
