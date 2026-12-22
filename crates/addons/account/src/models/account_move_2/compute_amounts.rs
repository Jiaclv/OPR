//! The amount / payment-state computes of `AccountMove`
//! (`odoo/addons/account/models/account_move.py` lines 1212-1500):
//! `_compute_amount`, `_compute_payment_state`, `_compute_status_in_payment`,
//! the counter computes, `_compute_needed_terms` and `_compute_show_journal`.

use std::collections::HashMap;

use odoo::prelude::*;
use odoo_orm::fields_temporal::{date_context_today, date_to_date};
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_tools::sql::{SqlArg, SQL};

use super::helpers::{call_value, rec_ids_value, static_selection_of};

method! {
    /// `_compute_amount(self)` (account_move.py:1212),
    /// `@api.depends('line_ids.balance', 'line_ids.amount_currency',
    /// 'line_ids.amount_residual', 'line_ids.amount_residual_currency',
    /// 'tax_totals', 'state')`.
    pub async fn _compute_amount(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.recs("line_ids").await?.fetch(Some(&[
            "debit",
            "balance",
            "amount_currency",
            "amount_residual",
            "amount_residual_currency",
            "display_type",
            "tax_repartition_line_id",
        ])).await?;
        for mv in recs.iter() {
            let mut total_untaxed = 0.0f64;
            let mut total_untaxed_currency = 0.0f64;
            let mut total_tax = 0.0f64;
            let mut total_tax_currency = 0.0f64;
            let mut total_residual = 0.0f64;
            let mut total_residual_currency = 0.0f64;
            let mut total_reconciled = 0.0f64;
            let mut total_reconciled_currency = 0.0f64;
            let mut total = 0.0f64;
            let mut total_currency = 0.0f64;

            // Python evaluates `move.is_invoice(True)` inside the line loop;
            // the value cannot change during it, so it is bound once per move
            let is_invoice = call_value(
                mv.call("is_invoice", &[v!(true)], &Object::new()).await?,
            )
            .is_truthy();

            for line in mv.recs("line_ids").await?.iter() {
                let display_type = line.get("display_type").await?.to_string();
                let balance = line.get("balance").await?.to_f64().unwrap_or(0.0);
                let amount_currency = line.get("amount_currency").await?.to_f64().unwrap_or(0.0);
                if is_invoice {
                    // === Invoices ===
                    let is_tax_line = display_type == "tax"
                        || display_type == "non_deductible_tax"
                        || (display_type == "rounding"
                            && line.get("tax_repartition_line_id").await?.is_truthy());
                    if is_tax_line {
                        // Tax amount.
                        total_tax += balance;
                        total_tax_currency += amount_currency;
                        total += balance;
                        total_currency += amount_currency;
                    } else if display_type == "product"
                        || display_type == "rounding"
                        || display_type == "non_deductible_product"
                        || display_type == "non_deductible_product_total"
                    {
                        // Untaxed amount.
                        total_untaxed += balance;
                        total_untaxed_currency += amount_currency;
                        total += balance;
                        total_currency += amount_currency;
                    } else if display_type == "payment_term" {
                        // Residual and reconciled amounts.
                        let amount_residual = line.get("amount_residual").await?.to_f64().unwrap_or(0.0);
                        let amount_residual_currency = line.get("amount_residual_currency").await?.to_f64().unwrap_or(0.0);
                        total_residual += amount_residual;
                        total_residual_currency += amount_residual_currency;
                        total_reconciled += balance - amount_residual;
                        total_reconciled_currency += amount_currency - amount_residual_currency;
                    }
                } else {
                    // === Miscellaneous journal entry ===
                    if line.get("debit").await?.is_truthy() {
                        total += balance;
                        total_currency += amount_currency;
                    }
                }
            }

            let sign = mv.get("direction_sign").await?.to_f64().unwrap_or(0.0);
            let move_type = mv.get("move_type").await?;
            let is_entry = move_type == v!("entry");
            mv.set("amount_untaxed", sign * total_untaxed_currency).await?;
            mv.set("amount_tax", sign * total_tax_currency).await?;
            mv.set("amount_total", sign * total_currency).await?;
            mv.set("amount_untaxed_signed", -total_untaxed).await?;
            mv.set("amount_untaxed_in_currency_signed", -total_untaxed_currency).await?;
            mv.set("amount_tax_signed", -total_tax).await?;
            mv.set(
                "amount_total_signed",
                if is_entry { total.abs() } else { -total },
            ).await?;
            let amount_total = mv.get("amount_total").await?.to_f64().unwrap_or(0.0);
            mv.set(
                "amount_total_in_currency_signed",
                if is_entry { amount_total.abs() } else { -(sign * amount_total) },
            ).await?;
            let state = mv.get("state").await?;
            if state == v!("draft") {
                // The payment term lines are only synchronized when saving: follow the lines being edited.
                let tax_totals = mv.get("tax_totals").await?;
                let tax_totals = if tax_totals.is_truthy() {
                    tax_totals
                } else {
                    v!({})
                };
                let total_amount_currency = tax_totals
                    .get("total_amount_currency")
                    .and_then(Value::to_f64)
                    .unwrap_or(0.0);
                let total_amount = tax_totals
                    .get("total_amount")
                    .and_then(Value::to_f64)
                    .unwrap_or(0.0);
                mv.set(
                    "amount_residual",
                    total_amount_currency + sign * total_reconciled_currency,
                ).await?;
                mv.set(
                    "amount_residual_signed",
                    -sign * total_amount - total_reconciled,
                ).await?;
            } else {
                // The totals recomputed from the invoice lines may differ from the journal items (e.g. the tax
                // rounding method changed after posting): the open balance of the payment term lines is the reference.
                mv.set("amount_residual", -sign * total_residual_currency).await?;
                mv.set("amount_residual_signed", total_residual).await?;
            }
        }
        Ok(Ret::None)
    }
}

/// `_invoice_qualifies(move)` — the closure of `_compute_payment_state`
/// (account_move.py:1278): the move is an invoice whose residual amount
/// counts, posted or a draft with a non-zero total.
async fn invoice_qualifies(mv: &Records, env_company_currency: &Records) -> OdooResult<bool> {
    let currency = mv.recs("currency_id").await?;
    let currency = if !currency.is_empty() {
        currency
    } else {
        let company_currency = mv.recs("company_id").await?.recs("currency_id").await?;
        if !company_currency.is_empty() {
            company_currency
        } else {
            env_company_currency.clone()
        }
    };
    let amount_total = mv.get("amount_total").await?;
    let is_zero = call_value(
        currency.call("is_zero", &[amount_total], &Object::new()).await?,
    );
    let state = mv.get("state").await?;
    Ok(call_value(mv.call("is_invoice", &[v!(true)], &Object::new()).await?).is_truthy()
        && (state == v!("posted") || (state == v!("draft") && !is_zero.is_truthy())))
}

method! {
    /// `_compute_payment_state(self)` (account_move.py:1277),
    /// `@api.depends('amount_residual', 'move_type', 'state', 'company_id',
    /// 'reconciled_payment_ids.state')`.
    pub async fn _compute_payment_state(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let env_company_currency = recs.env().company().await?.recs("currency_id").await?;
        // the closure captures the currency by reference (a `Fn` closure)
        let env_cc = &env_company_currency;

        let groups = recs
            .grouped(|mv| async move {
                let payment_state = mv.get("payment_state").await?.to_string();
                if payment_state == "invoicing_legacy" {
                    return Ok(v!("legacy"));
                }
                if payment_state == "blocked" {
                    return Ok(v!("blocked"));
                }
                if invoice_qualifies(&mv, env_cc).await? {
                    Ok(v!("invoices"))
                } else {
                    Ok(v!("unpaid"))
                }
            })
            .await?;

        let mut unpaid = recs.browse(());
        let mut invoices = recs.browse(());
        for (_json_key, (key_value, group)) in groups {
            match key_value.as_str() {
                Some("unpaid") => unpaid = group,
                Some("invoices") => invoices = group,
                _ => {}
            }
        }
        unpaid.set("payment_state", v!("not_paid")).await?;

        // `stored_ids = tuple(invoices.ids)`
        let stored_ids: Vec<Value> = invoices.ids().iter().map(Id::to_value).collect();
        let mut payment_data: HashMap<String, Vec<Object>> = HashMap::new();
        if !stored_ids.is_empty() {
            recs.model("account.partial.reconcile").flush_model(None).await?;
            recs.model("account.payment").flush_model(Some(&["is_matched"])).await?;

            let mut queries: Vec<SQL> = Vec::new();
            for (source_field, counterpart_field) in
                [("debit_move_id", "credit_move_id"), ("credit_move_id", "debit_move_id")]
            {
                queries.push(SQL::format(
                    "\n                    SELECT\n                        source_line.id AS source_line_id,\n                        source_line.move_id AS source_move_id,\n                        account.account_type AS source_line_account_type,\n                        ARRAY_AGG(counterpart_move.move_type) AS counterpart_move_types,\n                        COALESCE(BOOL_AND(COALESCE(pay.is_matched, FALSE))\n                            FILTER (WHERE counterpart_move.origin_payment_id IS NOT NULL), TRUE) AS all_payments_matched,\n                        BOOL_OR(COALESCE(BOOL(pay.id), FALSE)) as has_payment,\n                        BOOL_OR(COALESCE(BOOL(counterpart_move.statement_line_id), FALSE)) as has_st_line\n                    FROM account_partial_reconcile part\n                    JOIN account_move_line source_line ON source_line.id = part.%s\n                    JOIN account_account account ON account.id = source_line.account_id\n                    JOIN account_move_line counterpart_line ON counterpart_line.id = part.%s\n                    JOIN account_move counterpart_move ON counterpart_move.id = counterpart_line.move_id\n                    LEFT JOIN account_payment pay ON pay.id = counterpart_move.origin_payment_id\n                    WHERE source_line.move_id IN %s AND counterpart_line.move_id != source_line.move_id\n                    GROUP BY source_line.id, source_line.move_id, account.account_type\n                ",
                    [
                        SqlArg::Sql(SQL::identifier(source_field)?),
                        SqlArg::Sql(SQL::identifier(counterpart_field)?),
                        SqlArg::Value(Value::Tuple(stored_ids.clone())),
                    ],
                )?);
            }

            let joined = SQL::new(" UNION ALL ")?.join(queries.into_iter().map(SqlArg::Sql))?;
            for row in recs.env().execute_query_dict(&joined).await? {
                let source_move_id = row.get("source_move_id").cloned().unwrap_or(Value::Null);
                payment_data
                    .entry(source_move_id.to_string())
                    .or_default()
                    .push(row);
            }
        }

        for invoice in invoices.iter() {
            let currency = invoice.recs("currency_id").await?;
            let currency = if !currency.is_empty() {
                currency
            } else {
                let company_currency = invoice.recs("company_id").await?.recs("currency_id").await?;
                if !company_currency.is_empty() {
                    company_currency
                } else {
                    env_company_currency.clone()
                }
            };
            // `payment_data.get(invoice.id, [])`, restricted on
            // 'receivable'/'payable' lines for invoices/expense entries
            let all_reconciliation_vals = invoice
                .id()?
                .as_i64()
                .and_then(|id| payment_data.get(&Value::Int(id).to_string()))
                .cloned()
                .unwrap_or_default();
            let mut reconciliation_vals: Vec<&Object> = Vec::new();
            for x in &all_reconciliation_vals {
                let account_type = x.get("source_line_account_type").cloned().unwrap_or(Value::Null);
                if account_type == v!("asset_receivable") || account_type == v!("liability_payable") {
                    reconciliation_vals.push(x);
                }
            }

            let mut new_pmt_state = v!("not_paid");
            let amount_residual = invoice.get("amount_residual").await?;
            let is_zero = call_value(
                currency.call("is_zero", &[amount_residual], &Object::new()).await?,
            );
            let state = invoice.get("state").await?;
            if is_zero.is_truthy() {
                let any_payment_or_st_line = reconciliation_vals.iter().any(|x| {
                    x.get("has_payment").map(Value::is_truthy).unwrap_or(false)
                        || x.get("has_st_line").map(Value::is_truthy).unwrap_or(false)
                });
                if any_payment_or_st_line {
                    // Check if the invoice/expense entry is fully paid or 'in_payment'.
                    let all_matched = reconciliation_vals.iter().all(|x| {
                        x.get("all_payments_matched").map(Value::is_truthy).unwrap_or(false)
                    });
                    if all_matched {
                        new_pmt_state = v!("paid");
                    } else {
                        new_pmt_state = call_value(
                            invoice
                                .call("_get_invoice_in_payment_state", &[], &Object::new())
                                .await?,
                        );
                    }
                } else {
                    new_pmt_state = v!("paid");

                    let mut reverse_move_types: Vec<String> = Vec::new();
                    for x in &reconciliation_vals {
                        for move_type in x
                            .get("counterpart_move_types")
                            .and_then(Value::as_slice)
                            .unwrap_or_default()
                        {
                            let move_type = move_type.to_string();
                            if !reverse_move_types.contains(&move_type) {
                                reverse_move_types.push(move_type);
                            }
                        }
                    }
                    let move_type = invoice.get("move_type").await?.to_string();
                    let has_only = |expected: &[&str]| -> bool {
                        reverse_move_types.len() == expected.len()
                            && expected.iter().all(|value| reverse_move_types.contains(&value.to_string()))
                    };
                    let in_reverse = (move_type == "in_invoice" || move_type == "in_receipt")
                        && (has_only(&["in_refund"]) || has_only(&["in_refund", "entry"]));
                    let out_reverse = (move_type == "out_invoice" || move_type == "out_receipt")
                        && (has_only(&["out_refund"]) || has_only(&["out_refund", "entry"]));
                    let misc_reverse = (move_type == "entry" || move_type == "out_refund" || move_type == "in_refund")
                        && has_only(&["entry"]);
                    if in_reverse || out_reverse || misc_reverse {
                        new_pmt_state = v!("reversed");
                    }
                }
            } else {
                // `invoice.matched_payment_ids.filtered(lambda p: not p.move_id
                //  and p.state == ...)` — truthy when at least one payment matches
                let matched_paid = matched_payments_of(&invoice, "paid").await?;
                let matched_reconciled = matched_payments_of(&invoice, "reconciled").await?;
                if state == v!("posted") && !matched_paid.is_empty() {
                    new_pmt_state = call_value(
                        invoice
                            .call("_get_invoice_in_payment_state", &[], &Object::new())
                            .await?,
                    );
                } else if !reconciliation_vals.is_empty() {
                    new_pmt_state = v!("partial");
                } else if state == v!("posted") && !matched_reconciled.is_empty() {
                    new_pmt_state = call_value(
                        invoice
                            .call("_get_invoice_in_payment_state", &[], &Object::new())
                            .await?,
                    );
                }
            }
            invoice.set("payment_state", new_pmt_state).await?;
        }
        Ok(Ret::None)
    }
}

/// `invoice.matched_payment_ids.filtered(lambda p: not p.move_id and
/// p.state == state)`.
async fn matched_payments_of(invoice: &Records, state: &'static str) -> OdooResult<Records> {
    invoice
        .recs("matched_payment_ids")
        .await?
        .filtered(|p| {
            Box::pin(async move {
                Ok(p.recs("move_id").await?.is_empty() && p.get("state").await? == v!(state))
            })
        })
        .await
}

method! {
    /// `_compute_status_in_payment(self)` (account_move.py:1372),
    /// `@api.depends('payment_state', 'state', 'is_move_sent')`.
    pub async fn _compute_status_in_payment(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for mv in recs.iter() {
            let state = mv.get("state").await?;
            let payment_state = mv.get("payment_state").await?.to_string();
            if state == v!("posted") {
                if ["partial", "in_payment", "paid", "reversed", "blocked"]
                    .contains(&payment_state.as_str())
                {
                    mv.set("status_in_payment", Value::from(payment_state)).await?;
                } else if mv.get("is_move_sent").await?.is_truthy() {
                    mv.set("status_in_payment", v!("sent")).await?;
                }
            } else if state == v!("draft") {
                if ["partial", "in_payment", "paid", "blocked"].contains(&payment_state.as_str()) {
                    mv.set("status_in_payment", Value::from(payment_state)).await?;
                }
            }

            if !mv.get("status_in_payment").await?.is_truthy() {
                mv.set("status_in_payment", state).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_payment_count(self)` (account_move.py:1397),
    /// `@api.depends('reconciled_payment_ids')`.
    pub async fn _compute_payment_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for invoice in recs.iter() {
            let count = invoice.recs("reconciled_payment_ids").await?.len();
            invoice.set("payment_count", Value::Int(count as i64)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_adjusting_entries_count(self)` (account_move.py:1402),
    /// `@api.depends('adjusting_entries_move_ids')`.
    pub async fn _compute_adjusting_entries_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for mv in recs.iter() {
            let count = mv.recs("adjusting_entries_move_ids").await?.len();
            mv.set("adjusting_entries_count", Value::Int(count as i64)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_adjusting_entry_origin_moves_count(self)` (account_move.py:1407),
    /// `@api.depends('adjusting_entry_origin_move_ids')`.
    pub async fn _compute_adjusting_entry_origin_moves_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for mv in recs.iter() {
            let count = mv.recs("adjusting_entry_origin_move_ids").await?.len();
            mv.set("adjusting_entry_origin_moves_count", Value::Int(count as i64)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_adjusting_entry_origin_label(self)` (account_move.py:1413),
    /// `@api.depends_context('lang')` + `@api.depends('adjusting_entry_origin_move_ids')`.
    pub async fn _compute_adjusting_entry_origin_label(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `dict(self._fields['move_type']._description_selection(self.env))`
        let field = recs.class().get_field("move_type")?;
        let move_type2string = static_selection_of(&field);
        for mv in recs.iter() {
            let origin_moves = mv.recs("adjusting_entry_origin_move_ids").await?;
            if origin_moves.len() == 1 {
                let move_type = origin_moves.get("move_type").await?.to_string();
                let label = move_type2string
                    .iter()
                    .find(|(value, _)| *value == move_type)
                    .map(|(_, label)| label.clone())
                    .unwrap_or_default();
                mv.set("adjusting_entry_origin_label", label).await?;
            } else {
                mv.set("adjusting_entry_origin_label", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_needed_terms(self)` (account_move.py:1422),
    /// `@api.depends('invoice_payment_term_id', 'invoice_date', 'currency_id',
    /// 'amount_total_in_currency_signed', 'invoice_date_due')`.
    pub async fn _compute_needed_terms(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let account_tax = recs.model("account.tax");
        for invoice in recs.iter() {
            // `is_draft = invoice.id != invoice._origin.id`
            let is_draft = invoice.id()? != invoice.origin().id()?;
            // `needed_terms` — Python dicts with `frozendict` keys; the port
            // keys an ordered list by the canonical JSON of the key and stores
            // the result as `list(needed_terms.items())` at the end
            let mut needed_terms: Vec<(Value, Object)> = Vec::new();
            invoice.set("needed_terms_dirty", Value::Bool(true)).await?;
            let is_inbound = call_value(
                invoice.call("is_inbound", &[v!(true)], &Object::new()).await?,
            );
            let mut sign = if is_inbound.is_truthy() { 1.0f64 } else { -1.0f64 };
            let is_invoice = call_value(
                invoice.call("is_invoice", &[v!(true)], &Object::new()).await?,
            );
            let invoice_line_ids = invoice.recs("invoice_line_ids").await?;
            if is_invoice.is_truthy() && !invoice_line_ids.is_empty() {
                let payment_term = invoice.recs("invoice_payment_term_id").await?;
                if !payment_term.is_empty() {
                    let mut tax_amount_currency = 0.0f64;
                    let mut tax_amount = 0.0f64;
                    let mut untaxed_amount_currency = 0.0f64;
                    let mut untaxed_amount = 0.0f64;
                    if is_draft {
                        sign = invoice.get("direction_sign").await?.to_f64().unwrap_or(0.0);
                        // `base_lines, _tax_lines = invoice._get_rounded_base_and_tax_lines(
                        //      round_from_tax_lines=False)` — the `def` is after
                        // line 1581 (unit account-mdl-account_move_3)
                        let ret = invoice
                            .call(
                                "_get_rounded_base_and_tax_lines",
                                &[],
                                &vals! {"round_from_tax_lines": false},
                            )
                            .await?;
                        let base_lines = call_value(ret)
                            .as_slice()
                            .and_then(|items| items.first().cloned())
                            .unwrap_or(Value::Bool(false));
                        let company = invoice.recs("company_id").await?;
                        let always_tax_exigible = invoice.get("always_tax_exigible").await?;
                        // `AccountTax._add_accounting_data_in_base_lines_tax_details(
                        //      base_lines, invoice.company_id,
                        //      include_caba_tags=invoice.always_tax_exigible)`
                        account_tax
                            .call(
                                "_add_accounting_data_in_base_lines_tax_details",
                                &[base_lines.clone(), rec_ids_value(&company)?],
                                &vals! {"include_caba_tags": always_tax_exigible},
                            )
                            .await?;
                        // `tax_results = AccountTax._prepare_tax_lines(base_lines, invoice.company_id)`
                        let tax_results = call_value(
                            account_tax
                                .call("_prepare_tax_lines", &[base_lines, rec_ids_value(&company)?], &Object::new())
                                .await?,
                        );
                        // `for _base_line, to_update in tax_results['base_lines_to_update']:`
                        for pair in tax_results
                            .get("base_lines_to_update")
                            .and_then(Value::as_slice)
                            .unwrap_or_default()
                        {
                            let Some(pair) = pair.as_slice() else { continue };
                            let to_update = pair.get(1).cloned().unwrap_or(v!({}));
                            untaxed_amount_currency += sign
                                * to_update.get("amount_currency").and_then(Value::to_f64).unwrap_or(0.0);
                            untaxed_amount += sign
                                * to_update.get("balance").and_then(Value::to_f64).unwrap_or(0.0);
                        }
                        // `for tax_line_vals in tax_results['tax_lines_to_add']:`
                        for tax_line_vals in tax_results
                            .get("tax_lines_to_add")
                            .and_then(Value::as_slice)
                            .unwrap_or_default()
                        {
                            tax_amount_currency += sign
                                * tax_line_vals.get("amount_currency").and_then(Value::to_f64).unwrap_or(0.0);
                            tax_amount += sign
                                * tax_line_vals.get("balance").and_then(Value::to_f64).unwrap_or(0.0);
                        }
                    } else {
                        let amount_tax = invoice.get("amount_tax").await?.to_f64().unwrap_or(0.0);
                        let amount_tax_signed = invoice.get("amount_tax_signed").await?.to_f64().unwrap_or(0.0);
                        let amount_untaxed = invoice.get("amount_untaxed").await?.to_f64().unwrap_or(0.0);
                        let amount_untaxed_signed = invoice.get("amount_untaxed_signed").await?.to_f64().unwrap_or(0.0);
                        tax_amount_currency = amount_tax * sign;
                        tax_amount = amount_tax_signed;
                        untaxed_amount_currency = amount_untaxed * sign;
                        untaxed_amount = amount_untaxed_signed;
                    }
                    // `invoice.invoice_payment_term_id._compute_terms(...)`
                    let invoice_date = invoice.get("invoice_date").await?;
                    let date = invoice.get("date").await?;
                    let date_ref = if invoice_date.is_truthy() {
                        invoice_date
                    } else if date.is_truthy() {
                        date
                    } else {
                        Value::from(date_context_today(&invoice, None).await?)
                    };
                    let currency = invoice.recs("currency_id").await?;
                    let currency = if !currency.is_empty() {
                        currency
                    } else {
                        let journal_currency = invoice.recs("journal_id").await?.recs("currency_id").await?;
                        if !journal_currency.is_empty() {
                            journal_currency
                        } else {
                            invoice.recs("company_currency_id").await?
                        }
                    };
                    let company = invoice.recs("company_id").await?;
                    let cash_rounding = invoice.recs("invoice_cash_rounding_id").await?;
                    let invoice_payment_terms = call_value(
                        payment_term
                            .call(
                                "_compute_terms",
                                &[],
                                &vals! {
                                    "date_ref": date_ref,
                                    "currency": rec_ids_value(&currency)?,
                                    "tax_amount_currency": tax_amount_currency,
                                    "tax_amount": tax_amount,
                                    "untaxed_amount_currency": untaxed_amount_currency,
                                    "untaxed_amount": untaxed_amount,
                                    "company": rec_ids_value(&company)?,
                                    "cash_rounding": rec_ids_value(&cash_rounding)?,
                                    "sign": sign,
                                },
                            )
                            .await?,
                    );
                    // `for term_line in invoice_payment_terms['line_ids']:`
                    for term_line in invoice_payment_terms
                        .get("line_ids")
                        .and_then(Value::as_slice)
                        .unwrap_or_default()
                    {
                        // `key = frozendict({'move_id': invoice.id,
                        //   'date_maturity': fields.Date.to_date(term_line.get('date')),
                        //   'discount_date': invoice_payment_terms.get('discount_date')})`
                        let date_maturity = date_to_date(&term_line.get("date").cloned().unwrap_or(Value::Bool(false)))?
                            .map(Value::from)
                            .unwrap_or(Value::Bool(false));
                        let discount_date = invoice_payment_terms
                            .get("discount_date")
                            .cloned()
                            .unwrap_or(Value::Bool(false));
                        let key = v!({
                            "move_id": invoice.id()?.to_value(),
                            "date_maturity": date_maturity,
                            "discount_date": discount_date.clone(),
                        });
                        let values = v!({
                            "balance": term_line.get("company_amount").cloned().unwrap_or(Value::Bool(false)),
                            "amount_currency": term_line.get("foreign_amount").cloned().unwrap_or(Value::Bool(false)),
                            "discount_date": discount_date,
                            "discount_balance": invoice_payment_terms
                                .get("discount_balance")
                                .cloned()
                                .unwrap_or(Value::Bool(false))
                                .to_f64()
                                .unwrap_or(0.0),
                            "discount_amount_currency": invoice_payment_terms
                                .get("discount_amount_currency")
                                .cloned()
                                .unwrap_or(Value::Bool(false))
                                .to_f64()
                                .unwrap_or(0.0),
                        });
                        // `if key not in needed_terms: needed_terms[key] = values`,
                        // else add the balance and amount_currency entries
                        let key_json = key.to_json().to_string();
                        if let Some(existing) = needed_terms
                            .iter_mut()
                            .find(|(existing_key, _)| existing_key.to_json().to_string() == key_json)
                        {
                            let balance = existing.1.get("balance").and_then(Value::to_f64).unwrap_or(0.0)
                                + values.get("balance").and_then(Value::to_f64).unwrap_or(0.0);
                            let amount_currency = existing
                                .1
                                .get("amount_currency")
                                .and_then(Value::to_f64)
                                .unwrap_or(0.0)
                                + values.get("amount_currency").and_then(Value::to_f64).unwrap_or(0.0);
                            existing.1.insert("balance".to_string(), Value::from(balance));
                            existing.1.insert("amount_currency".to_string(), Value::from(amount_currency));
                        } else {
                            needed_terms.push((key.clone(), values.as_object().cloned().unwrap_or_default()));
                        }
                    }
                } else {
                    // `needed_terms[frozendict({'move_id': invoice.id,
                    //   'date_maturity': fields.Date.to_date(invoice.invoice_date_due),
                    //   'discount_date': False, 'discount_balance': 0.0,
                    //   'discount_amount_currency': 0.0})] = {...}`
                    let invoice_date_due = invoice.get("invoice_date_due").await?;
                    let date_maturity = date_to_date(&invoice_date_due)?
                        .map(Value::from)
                        .unwrap_or(Value::Bool(false));
                    let amount_total_signed = invoice.get("amount_total_signed").await?;
                    let amount_total_in_currency_signed = invoice.get("amount_total_in_currency_signed").await?;
                    let key = v!({
                        "move_id": invoice.id()?.to_value(),
                        "date_maturity": date_maturity,
                        "discount_date": false,
                        "discount_balance": 0.0,
                        "discount_amount_currency": 0.0,
                    });
                    let values = v!({
                        "balance": amount_total_signed,
                        "amount_currency": amount_total_in_currency_signed,
                    });
                    needed_terms.push((key.clone(), values.as_object().cloned().unwrap_or_default()));
                }
            }
            // `invoice.needed_terms = list(needed_terms.items())`
            let items: Vec<Value> = needed_terms
                .into_iter()
                .map(|(key, values)| Value::Tuple(vec![key, Value::Object(values)]))
                .collect();
            invoice.set("needed_terms", Value::from_vec(items)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_show_journal(self)` (account_move.py:1494),
    /// `@api.depends('suitable_journal_ids')`.
    pub async fn _compute_show_journal(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for mv in recs.iter() {
            let suitable_journal_ids = mv.recs("suitable_journal_ids").await?;
            let journal = mv.recs("journal_id").await?;
            // `move.journal_id and move.journal_id not in
            //  move.suitable_journal_ids._origin`
            let journal_missing =
                !journal.is_empty() && !suitable_journal_ids.origin().contains(&journal)?;
            let show = suitable_journal_ids.len() > 1 || journal_missing;
            mv.set("show_journal", Value::Bool(show)).await?;
        }
        Ok(Ret::None)
    }
}
