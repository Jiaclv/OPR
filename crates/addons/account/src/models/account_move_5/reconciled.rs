//! The reconciliation helpers of `account.move`
//! (`odoo/addons/account/models/account_move.py` lines 5570-5950): the
//! reconciled journal items, the partial reconciliations (including the big
//! SQL union of `_get_all_reconciled_invoice_partials`) and the early
//! payment discount detection.
//!
//! Python returns rows carrying records (`aml`, `currency`, the
//! `(partial, amount, invoice_line)` tuples); the port carries their ids
//! (contract §14).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_tools::sql::SQL;

use super::{call_recs, call_value, ids_of_value, rec_ids_value};

method! {
    /// `_get_reconciled_amls(self)` (account_move.py:5570): helper used to
    /// retrieve the reconciled move lines on this journal entry.
    pub async fn _get_reconciled_amls(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let line_ids = recs.recs("line_ids").await?;
        // filtered(lambda line: line.account_id.account_type in
        //          ('asset_receivable', 'liability_payable'))
        let reconciled_lines = line_ids
            .filtered(|line| {
                Box::pin(async move {
                    let account_type = line.recs("account_id").await?.get("account_type").await?;
                    Ok(account_type == v!("asset_receivable") || account_type == v!("liability_payable"))
                })
            })
            .await?;
        let debits = reconciled_lines.mapped_recs("matched_debit_ids.debit_move_id").await?;
        let credits = reconciled_lines.mapped_recs("matched_credit_ids.credit_move_id").await?;
        Ok(Ret::Records(debits.concat_one(&credits)?))
    }
}

method! {
    /// `_get_reconciled_payments(self)` (account_move.py:5575): helper used to
    /// retrieve the reconciled payments on this journal entry.
    pub async fn _get_reconciled_payments(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let amls = call_recs(recs.call("_get_reconciled_amls", &[], &Object::new()).await?, recs);
        let payments = amls.mapped_recs("move_id.origin_payment_id").await?;
        Ok(Ret::Records(payments))
    }
}

method! {
    /// `_get_reconciled_statement_lines(self)` (account_move.py:5579): helper
    /// used to retrieve the reconciled statement lines on this journal entry.
    pub async fn _get_reconciled_statement_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let amls = call_recs(recs.call("_get_reconciled_amls", &[], &Object::new()).await?, recs);
        let statement_lines = amls.mapped_recs("move_id.statement_line_id").await?;
        Ok(Ret::Records(statement_lines))
    }
}

method! {
    /// `_get_reconciled_invoices(self)` (account_move.py:5583): helper used to
    /// retrieve the reconciled invoices on this journal entry.
    pub async fn _get_reconciled_invoices(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let amls = call_recs(recs.call("_get_reconciled_amls", &[], &Object::new()).await?, recs);
        let moves = amls.mapped_recs("move_id").await?;
        let invoices = moves
            .filtered(|mv| {
                Box::pin(async move {
                    let ret = mv.call("is_invoice", &[v!(true)], &Object::new()).await?;
                    Ok(call_value(ret).is_truthy())
                })
            })
            .await?;
        Ok(Ret::Records(invoices))
    }
}

method! {
    /// `_get_all_reconciled_invoice_partials(self)` (account_move.py:5587):
    /// partials linked to the receivable / payable + partials linked to a
    /// CABA entry.
    ///
    /// The Python rows carry the `aml` and `currency` records; the port
    /// carries their ids under the same keys (contract §14).
    pub async fn _get_all_reconciled_invoice_partials(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;

        let mut queries: Vec<SQL> = Vec::new();
        let line_ids = recs.recs("line_ids").await?;
        let reconciled_lines = line_ids
            .filtered(|l| {
                Box::pin(async move {
                    let account_type = l.get("account_type").await?;
                    Ok(account_type == v!("asset_receivable") || account_type == v!("liability_payable"))
                })
            })
            .await?;
        let tax_lines = line_ids.filtered_field("tax_repartition_line_id").await?;
        if !reconciled_lines.is_empty() {
            let reconciled_line_ids = Value::Tuple(
                reconciled_lines.int_ids()?.into_iter().map(Value::Int).collect::<Vec<_>>(),
            );
            queries.push(SQL::format(
                r#"
                        SELECT
                            part.id AS partial_id,
                            counterpart_line.id AS aml_id,
                            counterpart_line.move_id AS aml_move_id,
                            'undefined' AS is_exchange,
                            FALSE AS is_caba,
                            part.exchange_move_id,
                            part.amount AS part_amount,
                            part.debit_amount_currency AS part_amount_currency,
                            part.debit_currency_id AS part_currency_id,
                            counterpart_line.company_currency_id AS part_company_currency_id
                        FROM account_partial_reconcile part
                        JOIN account_move_line counterpart_line ON counterpart_line.id = part.credit_move_id
                        WHERE part.debit_move_id IN %s

                        UNION ALL

                        SELECT
                            part.id AS partial_id,
                            counterpart_line.id AS aml_id,
                            counterpart_line.move_id AS aml_move_id,
                            'undefined' AS is_exchange,
                            FALSE AS is_caba,
                            part.exchange_move_id,
                            part.amount AS part_amount,
                            part.credit_amount_currency AS part_amount_currency,
                            part.credit_currency_id AS part_currency_id,
                            counterpart_line.company_currency_id AS part_company_currency_id
                        FROM account_partial_reconcile part
                        JOIN account_move_line counterpart_line ON counterpart_line.id = part.debit_move_id
                        WHERE part.credit_move_id IN %s

                        UNION ALL

                        SELECT
                            part2.id AS partial_id,
                            exchange_line.id AS aml_id,
                            exchange_line.move_id AS aml_move_id,
                            'true' AS is_exchange,
                            FALSE AS is_caba,
                            NULL AS exchange_move_id,
                            part2.amount AS part_amount,
                            part2.debit_amount_currency AS part_amount_currency,
                            part2.debit_currency_id AS part_currency_id,
                            counterpart_line.company_currency_id AS part_company_currency_id
                        FROM account_partial_reconcile part
                        JOIN account_move_line counterpart_line ON counterpart_line.id = part.credit_move_id
                        JOIN account_partial_reconcile part2 ON part2.credit_move_id = counterpart_line.id
                        JOIN account_move_line exchange_line ON
                            exchange_line.id = part2.debit_move_id
                            AND exchange_line.move_id = part.exchange_move_id
                        WHERE
                            part.debit_move_id IN %s
                            AND part.exchange_move_id IS NOT NULL

                        UNION ALL

                        SELECT
                            part2.id AS partial_id,
                            exchange_line.id AS aml_id,
                            exchange_line.move_id AS aml_move_id,
                            'true' AS is_exchange,
                            FALSE AS is_caba,
                            NULL AS exchange_move_id,
                            part2.amount AS part_amount,
                            part2.credit_amount_currency AS part_amount_currency,
                            part2.credit_currency_id AS part_currency_id,
                            counterpart_line.company_currency_id AS part_company_currency_id
                        FROM account_partial_reconcile part
                        JOIN account_move_line counterpart_line ON counterpart_line.id = part.debit_move_id
                        JOIN account_partial_reconcile part2 ON part2.debit_move_id = counterpart_line.id
                        JOIN account_move_line exchange_line ON
                            exchange_line.id = part2.credit_move_id
                            AND exchange_line.move_id = part.exchange_move_id
                        WHERE
                            part.credit_move_id IN %s
                            AND part.exchange_move_id IS NOT NULL
                    "#,
                [
                    reconciled_line_ids.clone().into(),
                    reconciled_line_ids.clone().into(),
                    reconciled_line_ids.clone().into(),
                    reconciled_line_ids.into(),
                ],
            )?);
        }
        if !tax_lines.is_empty() {
            let tax_line_ids =
                Value::Tuple(tax_lines.int_ids()?.into_iter().map(Value::Int).collect::<Vec<_>>());
            queries.push(SQL::format(
                r#"
                        SELECT
                            part.id AS partial_id,
                            counterpart_line.id AS aml_id,
                            counterpart_line.move_id AS aml_move_id,
                            'undefined' AS is_exchange,
                            TRUE AS is_caba,
                            part.exchange_move_id,
                            part.amount AS part_amount,
                            part.debit_amount_currency AS part_amount_currency,
                            part.debit_currency_id AS part_currency_id,
                            counterpart_line.company_currency_id AS part_company_currency_id
                        FROM account_partial_reconcile part
                        JOIN account_move_line counterpart_line ON counterpart_line.id = part.credit_move_id
                        WHERE part.debit_move_id IN %s

                        UNION ALL

                        SELECT
                            part.id AS partial_id,
                            counterpart_line.id AS aml_id,
                            counterpart_line.move_id AS aml_move_id,
                            'undefined' AS is_exchange,
                            TRUE AS is_caba,
                            part.exchange_move_id,
                            part.amount AS part_amount,
                            part.credit_amount_currency AS part_amount_currency,
                            part.credit_currency_id AS part_currency_id,
                            counterpart_line.company_currency_id AS part_company_currency_id
                        FROM account_partial_reconcile part
                        JOIN account_move_line counterpart_line ON counterpart_line.id = part.debit_move_id
                        WHERE part.credit_move_id IN %s

                        UNION ALL

                        SELECT
                            part2.id AS partial_id,
                            exchange_line.id AS aml_id,
                            exchange_line.move_id AS aml_move_id,
                            'true' AS is_exchange,
                            TRUE AS is_caba,
                            NULL AS exchange_move_id,
                            part2.amount AS part_amount,
                            part2.debit_amount_currency AS part_amount_currency,
                            part2.debit_currency_id AS part_currency_id,
                            counterpart_line.company_currency_id AS part_company_currency_id
                        FROM account_partial_reconcile part
                        JOIN account_move_line counterpart_line ON counterpart_line.id = part.credit_move_id
                        JOIN account_partial_reconcile part2 ON part2.credit_move_id = counterpart_line.id
                        JOIN account_move_line exchange_line ON
                            exchange_line.id = part2.debit_move_id
                            AND exchange_line.move_id = part.exchange_move_id
                        WHERE
                            part.debit_move_id IN %s
                            AND part.exchange_move_id IS NOT NULL

                        UNION ALL

                        SELECT
                            part2.id AS partial_id,
                            exchange_line.id AS aml_id,
                            exchange_line.move_id AS aml_move_id,
                            'true' AS is_exchange,
                            TRUE AS is_caba,
                            NULL AS exchange_move_id,
                            part2.amount AS part_amount,
                            part2.credit_amount_currency AS part_amount_currency,
                            part2.credit_currency_id AS part_currency_id,
                            counterpart_line.company_currency_id AS part_company_currency_id
                        FROM account_partial_reconcile part
                        JOIN account_move_line counterpart_line ON counterpart_line.id = part.debit_move_id
                        JOIN account_partial_reconcile part2 ON part2.debit_move_id = counterpart_line.id
                        JOIN account_move_line exchange_line ON
                            exchange_line.id = part2.credit_move_id
                            AND exchange_line.move_id = part.exchange_move_id
                        WHERE
                            part.credit_move_id IN %s
                            AND part.exchange_move_id IS NOT NULL
                    "#,
                [
                    tax_line_ids.clone().into(),
                    tax_line_ids.clone().into(),
                    tax_line_ids.clone().into(),
                    tax_line_ids.into(),
                ],
            )?);
        }

        if queries.is_empty() {
            return Ok(Ret::Value(Value::Array(Vec::new())));
        }

        recs
            .model("account.partial.reconcile")
            .flush_model(Some(&[
                "credit_amount_currency",
                "credit_move_id",
                "debit_amount_currency",
                "debit_move_id",
                "exchange_move_id",
                "amount",
            ]))
            .await?;
        recs
            .model("account.move.line")
            .flush_model(Some(&["move_id", "company_currency_id"]))
            .await?;

        // rows = self.env.execute_query_dict(SQL("%s ORDER BY aml_id, partial_id",
        //                                       SQL(" UNION ALL ").join(queries)))
        let union = SQL::new(" UNION ALL ")?.join(queries.into_iter().map(odoo_tools::sql::SqlArg::Sql))?;
        let sql = SQL::format("%s ORDER BY aml_id, partial_id", [union.into()])?;
        let rows = recs.env().execute_query_dict(&sql).await?;

        let mut aml_ids: Vec<i64> = Vec::new();
        let mut currency_ids: Vec<i64> = Vec::new();
        let mut exchange_move_ids: Vec<i64> = Vec::new();
        for row in &rows {
            if let Some(id) = row.get("exchange_move_id").and_then(Value::as_i64) {
                if !exchange_move_ids.contains(&id) {
                    exchange_move_ids.push(id);
                }
            }
            if let Some(id) = row.get("aml_id").and_then(Value::as_i64) {
                if !aml_ids.contains(&id) {
                    aml_ids.push(id);
                }
            }
            for key in ["part_currency_id", "part_company_currency_id"] {
                if let Some(id) = row.get(key).and_then(Value::as_i64) {
                    if !currency_ids.contains(&id) {
                        currency_ids.push(id);
                    }
                }
            }
        }

        let aml_model = recs.model("account.move.line");
        let amls = aml_model.browse(aml_ids);
        let currencies = recs.model("res.currency").browse(currency_ids);

        // sort by (row['aml'].date, row['aml'].id) before the records are
        // replaced by their ids in the rows
        let aml_dates = amls.mapped("date").await?;
        let date_of = |aml_id: Option<i64>| -> OdooResult<Value> {
            for (i, id) in amls.ids().iter().enumerate() {
                if id.as_i64() == aml_id {
                    return Ok(aml_dates.get(i).cloned().unwrap_or(Value::Bool(false)));
                }
            }
            Ok(Value::Bool(false))
        };
        let mut indexed: Vec<(Value, i64, Object)> = Vec::with_capacity(rows.len());
        for row in rows {
            let aml_id = row.get("aml_id").and_then(Value::as_i64);
            let date = date_of(aml_id)?;
            let sort_id = aml_id.unwrap_or_default();
            indexed.push((date, sort_id, row));
        }
        indexed.sort_by(|a, b| {
            let date_order = a.0.py_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal);
            date_order.then_with(|| a.1.cmp(&b.1))
        });

        let mut out_rows = Vec::with_capacity(indexed.len());
        for (date, _sort_id, mut row) in indexed {
            let _ = date;
            // row['aml'] = aml_ids_mapping[row['aml_id']] — the port stores
            // the aml ids
            row.insert("aml".to_string(), row.get("aml_id").cloned().unwrap_or(Value::Bool(false)));
            let mut is_exchange = row.get("is_exchange").cloned().unwrap_or(Value::Bool(false));
            if is_exchange == v!("undefined") {
                // row['is_exchange'] = 'true' if row['aml_move_id'] in
                // exchange_move_ids else 'false'
                let in_exchange_moves = aml_move_id_of(&row)
                    .map(|aml_move_id| exchange_move_ids.contains(&aml_move_id))
                    .unwrap_or(false);
                is_exchange = Value::from(in_exchange_moves);
            }
            if is_exchange == Value::Bool(false) {
                row.insert("is_exchange".to_string(), Value::Bool(false));
                row.insert(
                    "amount".to_string(),
                    row.get("part_amount_currency").cloned().unwrap_or(Value::Bool(false)),
                );
                row.insert(
                    "currency".to_string(),
                    currency_id_of(&row, "part_currency_id", &currencies)?,
                );
            } else if is_exchange == Value::Bool(true) {
                row.insert("is_exchange".to_string(), Value::Bool(true));
                row.insert(
                    "amount".to_string(),
                    row.get("part_amount").cloned().unwrap_or(Value::Bool(false)),
                );
                row.insert(
                    "currency".to_string(),
                    currency_id_of(&row, "part_company_currency_id", &currencies)?,
                );
            }
            // (row for row in rows if row['is_exchange'] or not row['is_caba'])
            let is_caba = row.get("is_caba").map_or(false, Value::is_truthy);
            if row.get("is_exchange").map_or(false, Value::is_truthy) || !is_caba {
                out_rows.push(row);
            }
        }
        Ok(Ret::Value(Value::from_vec(out_rows)))
    }
}

/// `row['aml_move_id']`.
fn aml_move_id_of(row: &Object) -> Option<i64> {
    row.get("aml_move_id").and_then(Value::as_i64)
}

/// `currency_ids_mapping[row[key]]` — the currency ids stand for the records
/// (contract §14).
fn currency_id_of(row: &Object, key: &str, _currencies: &Records) -> OdooResult<Value> {
    Ok(row.get(key).cloned().unwrap_or(Value::Bool(false)))
}

method! {
    /// `_get_reconciled_invoices_partials(self)` (account_move.py:5817):
    /// helper to retrieve the details about reconciled invoices.
    ///
    /// :return A list of tuple (partial, amount, invoice_line).
    ///
    /// Python returns a tuple of (partials, exchange_diff_moves) where the
    /// partials carry records; the port carries `[partial_id, amount,
    /// line_id]` triples and the exchange move ids (contract §14).
    pub async fn _get_reconciled_invoices_partials(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let pay_term_lines = recs
            .recs("line_ids")
            .await?
            .filtered(|line| {
                Box::pin(async move {
                    let account_type = line.get("account_type").await?;
                    Ok(account_type == v!("asset_receivable") || account_type == v!("liability_payable"))
                })
            })
            .await?;
        let mut invoice_partials: Vec<Value> = Vec::new();
        let mut exchange_diff_moves: Vec<Value> = Vec::new();

        let matched_debits = pay_term_lines.mapped_recs("matched_debit_ids").await?;
        for partial in matched_debits.iter() {
            invoice_partials.push(Value::from_vec(vec![
                partial.get("id").await?,
                partial.get("credit_amount_currency").await?,
                partial.recs("debit_move_id").await?.get("id").await?,
            ]));
            let exchange_move = partial.recs("exchange_move_id").await?;
            if !exchange_move.is_empty() {
                exchange_diff_moves.push(exchange_move.get("id").await?);
            }
        }
        let matched_credits = pay_term_lines.mapped_recs("matched_credit_ids").await?;
        for partial in matched_credits.iter() {
            invoice_partials.push(Value::from_vec(vec![
                partial.get("id").await?,
                partial.get("debit_amount_currency").await?,
                partial.recs("credit_move_id").await?.get("id").await?,
            ]));
            let exchange_move = partial.recs("exchange_move_id").await?;
            if !exchange_move.is_empty() {
                exchange_diff_moves.push(exchange_move.get("id").await?);
            }
        }
        Ok(Ret::Value(Value::from_vec(vec![
            Value::from_vec(invoice_partials),
            Value::from_vec(exchange_diff_moves),
        ])))
    }
}

method! {
    /// `_get_payment_term_epd_info(self)` (account_move.py:5837): return the
    /// payment term line and cash discount account that drive early payment
    /// discount detection on this invoice, or empty recordsets when the
    /// invoice has no early-discount payment term.
    ///
    /// The Python tuple of recordsets becomes `[payment_term_line_ids,
    /// account_ids]` (contract §14).
    pub async fn _get_payment_term_epd_info(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let payment_term = recs.recs("invoice_payment_term_id").await?;
        if !payment_term.get("early_discount").await?.is_truthy() {
            return Ok(Ret::Value(Value::from_vec(vec![
                rec_ids_value(&recs.model("account.move.line"))?,
                rec_ids_value(&recs.model("account.account"))?,
            ])));
        }
        let payment_term_line = recs
            .recs("line_ids")
            .await?
            .filtered(|l| Box::pin(async move { Ok(l.get("display_type").await? == v!("payment_term")) }))
            .await?;
        let cash_discount_account = if call_value(recs.call("is_inbound", &[v!(true)], &Object::new()).await?).is_truthy() {
            recs.recs("company_id").await?.recs("account_journal_early_pay_discount_loss_account_id").await?
        } else {
            recs.recs("company_id").await?.recs("account_journal_early_pay_discount_gain_account_id").await?
        };
        // cash_discount_account = self.fiscal_position_id.map_account(cash_discount_account)
        let cash_discount_account = call_recs(
            recs
                .recs("fiscal_position_id")
                .await?
                .call("map_account", &[rec_ids_value(&cash_discount_account)?], &Object::new())
                .await?,
            &recs.model("account.account"),
        );
        Ok(Ret::Value(Value::from_vec(vec![
            rec_ids_value(&payment_term_line)?,
            rec_ids_value(&cash_discount_account)?,
        ])))
    }
}

method! {
    /// `_is_early_payment_discount_applied(self, payment_move, amount,
    /// payment_term_line, cash_discount_account)` (account_move.py:5854).
    ///
    /// The Python `payment_move` / `payment_term_line` /
    /// `cash_discount_account` recordset arguments are passed as ids (contract
    /// §14).
    pub async fn _is_early_payment_discount_applied(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let payment_move_value: Value = p.get("payment_move", Value::Bool(false))?;
        let amount: Value = p.get("amount", Value::Bool(false))?;
        let payment_term_line_value: Value = p.get("payment_term_line", Value::Bool(false))?;
        let cash_discount_account_value: Value = p.get("cash_discount_account", Value::Bool(false))?;
        p.done()?;
        recs.ensure_one()?;
        let payment_move = recs.model("account.move").browse(ids_of_value(&payment_move_value));
        let payment_term_line = recs
            .model("account.move.line")
            .browse(ids_of_value(&payment_term_line_value));
        let cash_discount_account = recs
            .model("account.account")
            .browse(ids_of_value(&cash_discount_account_value));

        // total_discount = sum(line.amount_currency for line in payment_move.line_ids
        //                      if line.account_id == cash_discount_account
        //                      or line.tax_repartition_line_id)
        let mut total_discount = 0.0;
        for line in payment_move.recs("line_ids").await?.iter() {
            let account = line.recs("account_id").await?;
            let same_account = !cash_discount_account.is_empty()
                && !account.is_empty()
                && account.ids() == cash_discount_account.ids();
            let has_tax_rep = !line.recs("tax_repartition_line_id").await?.is_empty();
            if same_account || has_tax_rep {
                total_discount += line.get("amount_currency").await?.to_f64().unwrap_or(0.0);
            }
        }
        let epd_discount = payment_term_line.get("amount_currency").await?.to_f64().unwrap_or(0.0)
            - payment_term_line
                .get("discount_amount_currency")
                .await?
                .to_f64()
                .unwrap_or(0.0);
        // self.currency_id.compare_amounts(total_discount, epd_discount) == 0
        let compare_discounts = call_value(
            recs
                .recs("currency_id")
                .await?
                .call("compare_amounts", &[Value::from(total_discount), Value::from(epd_discount)], &Object::new())
                .await?,
        )
        .to_f64()
        .unwrap_or(0.0);
        // self.currency_id.compare_amounts(amount, self.amount_total) == 0
        let compare_amounts = call_value(
            recs
                .recs("currency_id")
                .await?
                .call(
                    "compare_amounts",
                    &[amount, recs.get("amount_total").await?],
                    &Object::new(),
                )
                .await?,
        )
        .to_f64()
        .unwrap_or(0.0);
        // bool(payment_term_line.discount_date and cash_discount_account
        //      and payment_move.date <= payment_term_line.discount_date
        //      and self.currency_id.compare_amounts(total_discount, epd_discount) == 0
        //      and self.currency_id.compare_amounts(amount, self.amount_total) == 0)
        let discount_date = payment_term_line.get("discount_date").await?;
        let payment_date = payment_move.get("date").await?;
        let before_discount_date = if !payment_date.is_truthy() {
            // Python: `False <= date` is a TypeError
            return Err(OdooError::internal(
                "TypeError: '<=' not supported between instances of 'bool' and 'datetime.date'",
            ));
        } else {
            matches!(
                payment_date.py_cmp(&discount_date),
                Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal)
            )
        };
        let applied = discount_date.is_truthy()
            && !cash_discount_account.is_empty()
            && before_discount_date
            && compare_discounts == 0.0
            && compare_amounts == 0.0;
        Ok(Ret::Value(Value::Bool(applied)))
    }
}

method! {
    /// `_get_reconciled_invoices_partials_for_receipt(self)`
    /// (account_move.py:5870): similar to
    /// `_get_reconciled_invoices_partials()`, but includes early payment
    /// discounts.
    ///
    /// :return: A list of row dicts, each representing a line on the payment
    /// receipt report. The `currency_invoice` / `currency_payment` records of
    /// the Python rows are carried as their ids (contract §14).
    pub async fn _get_reconciled_invoices_partials_for_receipt(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let partials_value = call_value(recs.call("_get_reconciled_invoices_partials", &[], &Object::new()).await?);
        let invoice_partials = partials_value.idx(0).cloned().unwrap_or(Value::Array(Vec::new()));

        let sign = if call_value(recs.call("is_inbound", &[v!(true)], &Object::new()).await?).is_truthy() {
            1.0
        } else {
            -1.0
        };
        // payment_term_line, cash_discount_account = self._get_payment_term_epd_info()
        let epd_info = call_value(recs.call("_get_payment_term_epd_info", &[], &Object::new()).await?);
        let payment_term_line = recs
            .model("account.move.line")
            .browse(ids_of_value(epd_info.idx(0).unwrap_or(&Value::Bool(false))));
        let cash_discount_account = recs
            .model("account.account")
            .browse(ids_of_value(epd_info.idx(1).unwrap_or(&Value::Bool(false))));

        let mut rows: Vec<Value> = Vec::new();
        if let Some(partials) = invoice_partials.as_slice() {
            for partial_values in partials {
                let partial_id = partial_values.idx(0).cloned().unwrap_or(Value::Bool(false));
                let amount = partial_values.idx(1).cloned().unwrap_or(Value::Bool(false));
                let counterpart_line_id = partial_values.idx(2).cloned().unwrap_or(Value::Bool(false));
                let partial = recs.model("account.partial.reconcile").browse(ids_of_value(&partial_id));
                let counterpart_line = recs
                    .model("account.move.line")
                    .browse(ids_of_value(&counterpart_line_id));
                let payment_move = counterpart_line.recs("move_id").await?;
                // counterpart_amount = partial.debit_amount_currency
                //     if counterpart_line == partial.debit_move_id
                //     else partial.credit_amount_currency
                let debit_move = partial.recs("debit_move_id").await?;
                let counterpart_amount = if !debit_move.is_empty() && debit_move.ids() == counterpart_line.ids() {
                    partial.get("debit_amount_currency").await?
                } else {
                    partial.get("credit_amount_currency").await?
                };
                let mut payment_row = vals! {
                    "date": payment_move.get("date").await?,
                    "name": payment_move.get("name").await?,
                    "ref": counterpart_line.recs("payment_id").await?.get("memo").await?,
                    "amount_invoice": Value::from(sign * amount.to_f64().unwrap_or(0.0)),
                    "amount_payment": Value::from(sign * counterpart_amount.to_f64().unwrap_or(0.0)),
                    "currency_invoice": recs.recs("currency_id").await?.get("id").await?,
                    "currency_payment": counterpart_line.recs("currency_id").await?.get("id").await?,
                };

                // Put an early payment discount on a separate line to avoid a
                // situation where the payment amount doesn't match the line in
                // the report (e.g. $96 payment with a $4 EPD) would show as $96
                // in the report header but $100 on the line.
                let epd_applied = call_value(
                    recs
                        .call(
                            "_is_early_payment_discount_applied",
                            &[
                                rec_ids_value(&payment_move)?,
                                amount.clone(),
                                rec_ids_value(&payment_term_line)?,
                                rec_ids_value(&cash_discount_account)?,
                            ],
                            &Object::new(),
                        )
                        .await?,
                );
                if epd_applied.is_truthy() {
                    let discount_amount_currency = payment_term_line.get("discount_amount_currency").await?;
                    let amount_currency = payment_term_line.get("amount_currency").await?;
                    payment_row.insert("amount_invoice".to_string(), discount_amount_currency.clone());
                    rows.push(Value::Object(payment_row));
                    let epd_row = vals! {
                        "date": Value::Bool(false),
                        "name": v!("Early Payment Discount"),
                        "ref": Value::Bool(false),
                        "amount_invoice": Value::from(
                            sign * (discount_amount_currency.to_f64().unwrap_or(0.0)
                                - amount_currency.to_f64().unwrap_or(0.0)),
                        ),
                        "amount_payment": Value::Bool(false),
                        "currency_invoice": recs.recs("currency_id").await?.get("id").await?,
                        "currency_payment": Value::Bool(false),
                    };
                    rows.push(Value::Object(epd_row));
                    continue;
                }

                // Put any write-off amount on a separate line for the same
                // reasons as the EPD line. A payment either applies an early
                // payment discount or books a write-off, never both.
                let payment = counterpart_line.recs("payment_id").await?;
                let payment_state = recs.get("payment_state").await?;
                if !payment.is_empty() && (payment_state == v!("in_payment") || payment_state == v!("paid")) {
                    // _, _, write_off_lines = payment._seek_for_lines()
                    let seek = call_value(payment.call("_seek_for_lines", &[], &Object::new()).await?);
                    let write_off_lines = recs
                        .model("account.move.line")
                        .browse(ids_of_value(seek.idx(2).unwrap_or(&Value::Bool(false))));
                    // is_epd_payment = any(invoice._is_early_payment_discount_applied(
                    //     payment_move, invoice.amount_total, *invoice._get_payment_term_epd_info())
                    //     for invoice in payment.reconciled_invoice_ids | payment.reconciled_bill_ids)
                    let reconciled_invoices = payment.recs("reconciled_invoice_ids").await?;
                    let reconciled_bills = payment.recs("reconciled_bill_ids").await?;
                    let invoices = reconciled_invoices.union_one(&reconciled_bills)?;
                    let mut is_epd_payment = false;
                    for invoice in invoices.iter() {
                        let epd_info =
                            call_value(invoice.call("_get_payment_term_epd_info", &[], &Object::new()).await?);
                        let applied = call_value(
                            invoice
                                .call(
                                    "_is_early_payment_discount_applied",
                                    &[
                                        rec_ids_value(&payment_move)?,
                                        invoice.get("amount_total").await?,
                                        epd_info.idx(0).cloned().unwrap_or(Value::Bool(false)),
                                        epd_info.idx(1).cloned().unwrap_or(Value::Bool(false)),
                                    ],
                                    &Object::new(),
                                )
                                .await?,
                        );
                        if applied.is_truthy() {
                            is_epd_payment = true;
                            break;
                        }
                    }
                    if !is_epd_payment && !write_off_lines.is_empty() {
                        // write_off_line = write_off_lines[:1]
                        let write_off_line_record = write_off_lines.at(0)?;
                        let payment_total = -sign
                            * counterpart_line
                                .get("amount_currency")
                                .await?
                                .to_f64()
                                .unwrap_or(0.0);

                        // amount and counterpart_amount are the same but in
                        // different currencies, so their ratio is this
                        // partial's exchange rate.
                        let amount_f = amount.to_f64().unwrap_or(0.0);
                        let counterpart_f = counterpart_amount.to_f64().unwrap_or(0.0);
                        let partial_exchange_rate = amount_f / counterpart_f; // exchange rate to go from payment to invoice currency
                        let write_off_payment = write_off_line_record
                            .get("amount_currency")
                            .await?
                            .to_f64()
                            .unwrap_or(0.0)
                            * (counterpart_f / payment_total);
                        let write_off_invoice = write_off_payment * partial_exchange_rate;
                        payment_row.insert(
                            "amount_invoice".to_string(),
                            Value::from(sign * amount_f - write_off_invoice),
                        );
                        payment_row.insert(
                            "amount_payment".to_string(),
                            Value::from(sign * counterpart_f - write_off_payment),
                        );
                        rows.push(Value::Object(payment_row));
                        let write_off_row = vals! {
                            "date": Value::Bool(false),
                            "name": write_off_line_record.get("name").await?,
                            "ref": Value::Bool(false),
                            "amount_invoice": Value::from(-sign * write_off_invoice),
                            "amount_payment": Value::Bool(false),
                            "currency_invoice": recs.recs("currency_id").await?.get("id").await?,
                            "currency_payment": Value::Bool(false),
                        };
                        rows.push(Value::Object(write_off_row));
                        continue;
                    }
                }

                rows.push(Value::Object(payment_row));
            }
        }
        Ok(Ret::Value(Value::from_vec(rows)))
    }
}
