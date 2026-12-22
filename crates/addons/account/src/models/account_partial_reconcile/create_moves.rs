//! Port of `odoo/addons/account/models/account_partial_reconcile.py`
//! lines 547-728: `_create_tax_cash_basis_moves` -- the creation of the tax
//! cash-basis journal entries from the collected values
//! (unit account-mdl-account_partial_reconcile; split out of `cash_basis.rs`
//! by topic, like the Python's "RECONCILIATION METHODS" section).

use std::collections::HashMap;

use odoo::prelude::*;

use odoo_orm::identifiers::Id;
use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;

use super::super::computes::max_date_of;
use super::super::{m2o_id_value, rec_ids_value_of, ret_value, val_f64};
use super::{
    collect_tax_cash_basis_values_impl, get_cash_basis_base_line_grouping_key_from_vals_impl,
    get_cash_basis_tax_line_grouping_key_from_vals_impl, prepare_cash_basis_base_line_vals_impl,
    prepare_cash_basis_counterpart_base_line_vals_impl, prepare_cash_basis_counterpart_tax_line_vals_impl,
    prepare_cash_basis_tax_line_vals_impl, rec_db_id,
};

/// One grouped cash-basis line: the Python
/// `partial_lines_to_create[grouping_key]` dict -- its `'vals'` entry and, for
/// tax lines, its `'tax_line'` entry.
pub(crate) struct GroupedLine {
    pub vals: Object,
    pub tax_line: Option<Records>,
}

/// The Python dict `partial_lines_to_create`: keyed by the grouping-key tuple
/// (`Value`, compared with Python equality -- `Value` is not `Hash`, so the
/// lookup is linear; the map holds one entry per line kind), in insertion
/// order like the Python dict.
pub(crate) struct GroupedLines {
    entries: Vec<(Value, GroupedLine)>,
}

impl GroupedLines {
    fn new() -> GroupedLines {
        GroupedLines { entries: Vec::new() }
    }

    /// Python: `grouping_key in partial_lines_to_create` + item access.
    fn get_mut(&mut self, key: &Value) -> Option<&mut GroupedLine> {
        self.entries.iter_mut().find(|(k, _)| k.py_eq(key)).map(|(_, v)| v)
    }

    /// Python: `partial_lines_to_create[grouping_key] = {...}`.
    fn insert(&mut self, key: Value, line: GroupedLine) {
        self.entries.push((key, line));
    }

    /// Python: `partial_lines_to_create.items()` (the loop below mutates the
    /// vals of each entry in place, like the Python does).
    fn iter_mut(&mut self) -> impl Iterator<Item = (&Value, &mut GroupedLine)> {
        self.entries.iter_mut().map(|(k, v)| (&*k, v))
    }
}

odoo_orm::method! {
    /// `_create_tax_cash_basis_moves(self)` (account_partial_reconcile.py:547):
    /// create the tax cash basis journal entries.
    /// :return: The newly created journal entries.
    pub async fn _create_tax_cash_basis_moves(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `tax_cash_basis_values_per_move = self._collect_tax_cash_basis_values()`
        let tax_cash_basis_values_per_move = collect_tax_cash_basis_values_impl(recs).await?;

        let mut moves_to_create_and_post: Vec<Object> = Vec::new();
        let mut moves_to_create_in_draft: Vec<Object> = Vec::new();
        // Python: `to_reconcile_after = []` -- (tax_line, move_index, sequence) triples.
        let mut to_reconcile_after: Vec<(Records, usize, i64)> = Vec::new();
        for entry in tax_cash_basis_values_per_move.values() {
            // Python: `move = move_values['move']`
            let move_rec = entry.move_record.clone();
            // Python: `pending_cash_basis_lines = []` -- appended below, never
            // read afterwards (kept for the correspondence with the Python).
            let mut _pending_cash_basis_lines: Vec<(Value, Value)> = Vec::new();
            // Python: `amount_residual_per_tax_line = {line.id: line.amount_residual_currency
            //     for line_type, line in move_values['to_process_lines'] if line_type == 'tax'}`
            let mut amount_residual_per_tax_line: HashMap<i64, f64> = HashMap::new();
            for (line_type, line) in &entry.to_process_lines {
                if line_type == &v!("tax") {
                    let line_id = rec_db_id(line)?;
                    let residual =
                        val_f64(&line.get("amount_residual_currency").await?, "line.amount_residual_currency")?;
                    amount_residual_per_tax_line.insert(line_id, residual);
                }
            }

            for partial_values in &entry.partials {
                // Python: `partial = partial_values['partial']`
                let partial = &partial_values.partial;

                // Init the journal entry.
                // Python: `journal = partial.company_id.tax_cash_basis_journal_id`
                let company = partial.recs("company_id").await?;
                let journal = company.recs("tax_cash_basis_journal_id").await?;
                // Python: `lock_date = move.company_id._get_user_fiscal_lock_date(journal)`
                let lock_date = ret_value(
                    move_rec.recs("company_id").await?.call(
                        "_get_user_fiscal_lock_date",
                        &[rec_ids_value_of(&journal)?],
                        &Object::new(),
                    ).await?,
                    "res.company._get_user_fiscal_lock_date",
                )?;
                // Python: `move_date = max(partial_values['payment_date'], lock_date + timedelta(days=1))`
                let lock_date = lock_date
                    .as_date()
                    .ok_or_else(|| OdooError::internal("_get_user_fiscal_lock_date did not return a date"))?;
                let lock_date_next = lock_date
                    .checked_add_signed(chrono::Duration::days(1))
                    .ok_or_else(|| OdooError::internal("date overflow computing the cash-basis move date"))?;
                let move_date = max_date_of(partial_values.payment_date.clone(), Value::from(lock_date_next))?;
                let mut move_vals = vals! {
                    "move_type": "entry",
                    "date": move_date,
                    "ref": move_rec.get("name").await?,
                    "journal_id": m2o_id_value(&journal),
                    "company_id": m2o_id_value(&company),
                    "line_ids": v!([]),
                    "tax_cash_basis_rec_id": m2o_id_value(partial),
                    "tax_cash_basis_origin_move_id": m2o_id_value(&move_rec),
                    "fiscal_position_id": m2o_id_value(&move_rec.recs("fiscal_position_id").await?),
                };

                // Tracking of lines grouped all together.
                // Used to reduce the number of generated lines and to avoid
                // rounding issues.
                let mut partial_lines_to_create = GroupedLines::new();

                for (caba_treatment, line) in &entry.to_process_lines {
                    // ==========================================================================
                    // Compute the balance of the current line on the cash basis entry.
                    // This balance is a percentage representing the part of the journal entry
                    // that is actually paid by the current partial.
                    // ==========================================================================

                    // Percentage expressed in the foreign currency.
                    // Python: `amount_currency = line.currency_id.round(
                    //     line.amount_currency * partial_values['percentage'])`
                    let raw = val_f64(&line.get("amount_currency").await?, "line.amount_currency")?
                        * partial_values.percentage;
                    let mut amount_currency = val_f64(
                        &ret_value(
                            line.recs("currency_id").await?.call("round", &[v!(raw)], &Object::new()).await?,
                            "res.currency.round",
                        )?,
                        "res.currency.round",
                    )?;
                    // Python:
                    // `if (caba_treatment == 'tax' and line.account_id.reconcile
                    //     and (move_values['is_fully_paid']
                    //          or line.currency_id.compare_amounts(
                    //              abs(line.amount_residual_currency), abs(amount_currency)) < 0)
                    //     and partial_values == move_values['partials'][-1]):`
                    let is_tax = caba_treatment == &v!("tax");
                    let is_base = caba_treatment == &v!("base");
                    let is_last_partial =
                        *partial_values == *entry.partials.last().expect("the partials list is not empty");
                    if is_tax && line.recs("account_id").await?.get("reconcile").await?.is_truthy() {
                        let is_fully_paid = entry
                            .values
                            .get("is_fully_paid")
                            .ok_or_else(|| OdooError::internal("move_values['is_fully_paid'] is missing"))?
                            .is_truthy();
                        let compare = val_f64(
                            &ret_value(
                                line.recs("currency_id").await?.call(
                                    "compare_amounts",
                                    &[
                                        v!(val_f64(&line.get("amount_residual_currency").await?, "line.amount_residual_currency")?.abs()),
                                        v!(amount_currency.abs()),
                                    ],
                                    &Object::new(),
                                ).await?,
                                "res.currency.compare_amounts",
                            )?,
                            "res.currency.compare_amounts",
                        )?;
                        if (is_fully_paid || compare < 0.0) && is_last_partial {
                            // If the move is supposed to be fully paid, and we're on the last partial for it,
                            // put the remaining amount to avoid rounding issues
                            // Python: `amount_currency = amount_residual_per_tax_line[line.id]`
                            let line_id = rec_db_id(line)?;
                            amount_currency = *amount_residual_per_tax_line
                                .get(&line_id)
                                .ok_or_else(|| OdooError::internal(format!("KeyError: {line_id}")))?;
                        }
                    }
                    if is_tax {
                        // Python: `amount_residual_per_tax_line[line.id] -= amount_currency`
                        let line_id = rec_db_id(line)?;
                        let residual = amount_residual_per_tax_line
                            .get_mut(&line_id)
                            .ok_or_else(|| OdooError::internal(format!("KeyError: {line_id}")))?;
                        *residual -= amount_currency;
                    }
                    // Python: `balance = partial_values['payment_rate']
                    //     and amount_currency / partial_values['payment_rate'] or 0.0`
                    // (a zero quotient is falsy like the 0.0 fallback, so both
                    // spellings agree)
                    let balance = if partial_values.payment_rate != 0.0 {
                        amount_currency / partial_values.payment_rate
                    } else {
                        0.0
                    };

                    // ==========================================================================
                    // Prepare the mirror cash basis journal item of the current line.
                    // Group them all together as much as possible to reduce the number of
                    // generated journal items.
                    // Also track the computed balance in order to avoid rounding issues when
                    // the journal entry will be fully paid. At that case, we expect the exact
                    // amount of each line has been covered by the cash basis journal entries
                    // and well reported in the Tax Report.
                    // ==========================================================================

                    let cb_line_vals: Object;
                    let grouping_key: Value;
                    if is_tax {
                        // Tax line.
                        // Python: `cb_line_vals = self._prepare_cash_basis_tax_line_vals(line, balance, amount_currency)`
                        cb_line_vals = prepare_cash_basis_tax_line_vals_impl(recs, line, balance, amount_currency).await?;
                        // Python: `grouping_key = self._get_cash_basis_tax_line_grouping_key_from_vals(cb_line_vals)`
                        grouping_key = get_cash_basis_tax_line_grouping_key_from_vals_impl(recs, &cb_line_vals).await?;
                    } else if is_base {
                        // Base line.
                        // Python: `cb_line_vals = self._prepare_cash_basis_base_line_vals(line, balance, amount_currency)`
                        let mut vals_ = prepare_cash_basis_base_line_vals_impl(recs, line, balance, amount_currency).await?;
                        // Python: `cb_line_vals['name'] = ' - '.join(filter(None, (
                        //     line.move_id.name, partial_values['counterpart_move'].name)))`
                        let move_name = line.recs("move_id").await?.get("name").await?;
                        let counterpart_name = partial_values.counterpart_move.get("name").await?;
                        let name = [move_name, counterpart_name]
                            .into_iter()
                            .filter(Value::is_truthy)
                            .map(|value| value.to_string())
                            .collect::<Vec<_>>()
                            .join(" - ");
                        vals_.insert("name".to_string(), Value::from(name));
                        cb_line_vals = vals_;
                        // Python: `grouping_key = self._get_cash_basis_base_line_grouping_key_from_vals(cb_line_vals)`
                        grouping_key = get_cash_basis_base_line_grouping_key_from_vals_impl(recs, &cb_line_vals).await?;
                    } else {
                        // Python leaves `cb_line_vals`/`grouping_key` unbound and
                        // raises NameError below; the port the internal error.
                        return Err(OdooError::internal("caba_treatment must be 'tax' or 'base'"));
                    }

                    // Python: `if grouping_key in partial_lines_to_create:`
                    if let Some(grouped) = partial_lines_to_create.get_mut(&grouping_key) {
                        let aggregated_vals = &mut grouped.vals;
                        // Python: `debit = aggregated_vals['debit'] + cb_line_vals['debit']`
                        let debit = val_f64(
                            aggregated_vals.get("debit").ok_or_else(|| OdooError::internal("aggregated_vals['debit'] is missing"))?,
                            "aggregated_vals['debit']",
                        )? + val_f64(
                            cb_line_vals.get("debit").ok_or_else(|| OdooError::internal("cb_line_vals['debit'] is missing"))?,
                            "cb_line_vals['debit']",
                        )?;
                        let credit = val_f64(
                            aggregated_vals.get("credit").ok_or_else(|| OdooError::internal("aggregated_vals['credit'] is missing"))?,
                            "aggregated_vals['credit']",
                        )? + val_f64(
                            cb_line_vals.get("credit").ok_or_else(|| OdooError::internal("cb_line_vals['credit'] is missing"))?,
                            "cb_line_vals['credit']",
                        )?;
                        let balance = debit - credit;

                        aggregated_vals.insert("debit".to_string(), if balance > 0.0 { v!(balance) } else { v!(0) });
                        aggregated_vals.insert("credit".to_string(), if balance < 0.0 { v!(-balance) } else { v!(0) });
                        aggregated_vals.insert(
                            "amount_currency".to_string(),
                            v!(val_f64(
                                aggregated_vals.get("amount_currency").ok_or_else(|| OdooError::internal("aggregated_vals['amount_currency'] is missing"))?,
                                "aggregated_vals['amount_currency']",
                            )? + val_f64(
                                cb_line_vals.get("amount_currency").ok_or_else(|| OdooError::internal("cb_line_vals['amount_currency'] is missing"))?,
                                "cb_line_vals['amount_currency']",
                            )?),
                        );

                        if is_tax {
                            aggregated_vals.insert(
                                "tax_base_amount".to_string(),
                                v!(val_f64(
                                    aggregated_vals.get("tax_base_amount").ok_or_else(|| OdooError::internal("aggregated_vals['tax_base_amount'] is missing"))?,
                                    "aggregated_vals['tax_base_amount']",
                                )? + val_f64(
                                    cb_line_vals.get("tax_base_amount").ok_or_else(|| OdooError::internal("cb_line_vals['tax_base_amount'] is missing"))?,
                                    "cb_line_vals['tax_base_amount']",
                                )?),
                            );
                            // Python: `partial_lines_to_create[grouping_key]['tax_line'] += line`
                            let merged = grouped
                                .tax_line
                                .as_ref()
                                .ok_or_else(|| OdooError::internal("the grouped tax line is missing"))?
                                .concat_one(line)?;
                            grouped.tax_line = Some(merged);
                        }
                    } else {
                        // Python: `partial_lines_to_create[grouping_key] = {'vals': cb_line_vals}`
                        let key = grouping_key.clone();
                        let mut grouped = GroupedLine { vals: cb_line_vals, tax_line: None };
                        // Python: `if caba_treatment == 'tax': ... {'tax_line': line}`
                        if is_tax {
                            grouped.tax_line = Some(line.clone());
                        }
                        partial_lines_to_create.insert(key, grouped);
                    }
                }

                // ==========================================================================
                // Create the counterpart journal items.
                // ==========================================================================

                // To be able to retrieve the correct matching between the tax lines to reconcile
                // later, the lines will be created using a specific sequence.
                let mut sequence: i64 = 0;

                // Python: `for grouping_key, aggregated_vals in partial_lines_to_create.items():`
                for (_grouping_key, grouped) in partial_lines_to_create.iter_mut() {
                    // Python: `line_vals = aggregated_vals['vals']; line_vals['sequence'] = sequence`
                    grouped.vals.insert("sequence".to_string(), v!(sequence));
                    // Python: `pending_cash_basis_lines.append((grouping_key, line_vals['amount_currency']))`
                    _pending_cash_basis_lines.push((
                        _grouping_key.clone(),
                        grouped.vals.get("amount_currency").cloned().unwrap_or(Value::Null),
                    ));

                    let mut counterpart_line_vals: Object;
                    // Python: `if 'tax_repartition_line_id' in line_vals:`
                    if grouped.vals.contains_key("tax_repartition_line_id") {
                        // Tax line.
                        // Python: `tax_line = aggregated_vals['tax_line']`
                        let tax_line = grouped
                            .tax_line
                            .as_ref()
                            .ok_or_else(|| OdooError::internal("the grouped tax line is missing"))?;
                        // Python: `counterpart_line_vals = self._prepare_cash_basis_counterpart_tax_line_vals(tax_line, line_vals)`
                        counterpart_line_vals =
                            prepare_cash_basis_counterpart_tax_line_vals_impl(tax_line, &grouped.vals).await?;
                        // Python: `counterpart_line_vals['sequence'] = sequence + 1`
                        counterpart_line_vals.insert("sequence".to_string(), v!(sequence + 1));

                        // Python: `move_index = len(moves_to_create_and_post) + len(moves_to_create_in_draft)`
                        let move_index = moves_to_create_and_post.len() + moves_to_create_in_draft.len();
                        // Python: `to_reconcile_after.append((tax_line, move_index, counterpart_line_vals['sequence']))`
                        to_reconcile_after.push((tax_line.clone(), move_index, sequence + 1));
                    } else {
                        // Base line.
                        // Python: `counterpart_line_vals = self._prepare_cash_basis_counterpart_base_line_vals(line_vals)`
                        counterpart_line_vals = prepare_cash_basis_counterpart_base_line_vals_impl(&grouped.vals)?;
                        // Python: `counterpart_line_vals['sequence'] = sequence + 1`
                        counterpart_line_vals.insert("sequence".to_string(), v!(sequence + 1));
                    }

                    // Python: `sequence += 2`
                    sequence += 2;
                    // Python: `move_vals['line_ids'] += [(0, 0, counterpart_line_vals), (0, 0, line_vals)]`
                    let line_ids = move_vals
                        .get_mut("line_ids")
                        .and_then(Value::as_array_mut)
                        .ok_or_else(|| OdooError::internal("move_vals['line_ids'] must be a list"))?;
                    line_ids.push(Value::Tuple(vec![v!(0), v!(0), Value::Object(counterpart_line_vals)]));
                    line_ids.push(Value::Tuple(vec![v!(0), v!(0), Value::Object(grouped.vals.clone())]));
                }

                // Python: `if partial_values['both_move_posted']:
                //     moves_to_create_and_post.append(move_vals)
                // else:
                //     moves_to_create_in_draft.append(move_vals)`
                if partial_values.both_move_posted {
                    moves_to_create_and_post.push(move_vals);
                } else {
                    moves_to_create_in_draft.push(move_vals);
                }
            }
        }

        // Python: `moves = self.env['account.move'].with_context(
        //     skip_invoice_sync=True, skip_invoice_line_sync=True, skip_account_move_synchronization=True,
        // ).create(moves_to_create_and_post + moves_to_create_in_draft)`
        let posted_count = moves_to_create_and_post.len();
        let moves = recs
            .model("account.move")
            .with_context(vals! {
                "skip_invoice_sync": true,
                "skip_invoice_line_sync": true,
                "skip_account_move_synchronization": true,
            })
            .create(moves_to_create_and_post.into_iter().chain(moves_to_create_in_draft).collect())
            .await?;
        // Python: `moves[:len(moves_to_create_and_post)]._post(soft=False)`
        moves
            .slice(0, Some(posted_count))
            .call("_post", &[], &vals! {"soft": false})
            .await?;

        // Reconcile the tax lines being on a reconcile tax basis transfer account.
        let mut reconciliation_plan: Vec<Records> = Vec::new();
        // Python: `exchange_account_per_move = self.env.context.get('exchange_account_per_move', {})`
        // The Python version mutates that dict in place (the context entry is
        // the very dict object when the key exists) so that the exchange
        // difference creation of account.move.line sees the mapping; the
        // port's context is shared and immutable, so the remapping below only
        // reaches this local copy (see the status file, Not ported).
        let mut exchange_account_per_move: HashMap<Records, Value> = HashMap::new();
        if let Some(Value::Object(mapping)) = recs.env().context().get("exchange_account_per_move") {
            for (move_key, account) in mapping {
                // The Python dict is keyed by move recordsets; the context form
                // carries the move id (a string key, as JSON does).
                let Ok(move_id) = move_key.parse::<i64>() else { continue };
                exchange_account_per_move
                    .insert(recs.model("account.move").browse(vec![Id::Db(move_id)]), account.clone());
            }
        }
        // Python: `for lines, move_index, sequence in to_reconcile_after:`
        for (lines, move_index, sequence) in &to_reconcile_after {
            // In expenses, all move lines are created manually without any grouping on tax lines.
            // In that case, 'lines' could be already reconciled.
            // Python: `lines = lines.filtered(lambda x: not x.reconciled)`
            let lines = lines
                .filtered(|x| Box::pin(async move { Ok(!x.get("reconciled").await?.is_truthy()) }))
                .await?;
            if lines.is_empty() {
                continue;
            }

            // Python: `counterpart_line = moves[move_index].line_ids.filtered(
            //     lambda line: line.sequence == sequence)`
            let caba_move = moves.at(*move_index as i64)?;
            let counterpart_line = caba_move
                .recs("line_ids").await?
                .filtered(|line| {
                    let sequence = *sequence;
                    Box::pin(async move { Ok(line.get("sequence").await? == Value::from(sequence)) })
                })
                .await?;

            // When dealing with tiny amounts, the line could have a zero amount and then, be already reconciled.
            // Python: `if counterpart_line.reconciled: continue`
            if counterpart_line.get("reconciled").await?.is_truthy() {
                continue;
            }

            // Python: `reconciliation_plan.append(counterpart_line + lines)`
            reconciliation_plan.push(counterpart_line.concat_one(&lines)?);
            // Python: `exchange_account_per_move[moves[move_index]] = exchange_account_per_move.get(lines.move_id)`
            let source = lines.mapped_recs("move_id").await?;
            let account = exchange_account_per_move.get(&source).cloned().unwrap_or(Value::Null);
            exchange_account_per_move.insert(caba_move.clone(), account);
        }

        // passing add_caba_vals in the context to make sure that any exchange diff that would be created for
        // this cash basis move would set the field draft_caba_move_vals accordingly on the partial
        // Python: `self.env['account.move.line'].with_context(add_caba_vals=True)._reconcile_plan(reconciliation_plan)`
        let plan: Vec<Value> =
            reconciliation_plan.iter().map(rec_ids_value_of).collect::<OdooResult<Vec<_>>>()?;
        recs.model("account.move.line")
            .with_context(vals! {"add_caba_vals": true})
            .call("_reconcile_plan", &[Value::from_vec(plan)], &Object::new())
            .await?;
        // Python: `return moves.with_env(self.env)`
        Ok(Ret::Records(moves.with_env(recs.env().clone())))
    }
}
