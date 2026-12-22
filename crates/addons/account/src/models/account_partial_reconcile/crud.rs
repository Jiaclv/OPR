//! Port of `odoo/addons/account/models/account_partial_reconcile.py`
//! lines 102-254: the low-level methods of `account.partial.reconcile`
//! (`unlink`, `create`, `_get_to_update_payments`, `_update_matching_number`)
//! (unit account-mdl-account_partial_reconcile).

use std::collections::HashMap;

use odoo::prelude::*;

use odoo_orm::identifiers::Id;
use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;

use super::{into_recs, rec_ids_value_of, ret_value, val_f64, OrderedIdMap};

// ---------------------------------------------------------------------------
// LOW-LEVEL METHODS (account_partial_reconcile.py:102-254).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `unlink(self)` (account_partial_reconcile.py:106). OVERRIDE to unlink
    /// full reconcile linked to the current partials and reverse the tax cash
    /// basis journal entries.
    pub async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;

        // Avoid cyclic unlink calls when removing the partials that could
        // remove some full reconcile and then, loop again and again.
        if recs.is_empty() {
            return Ok(Ret::Value(v!(true)));
        }

        // Get the payments without journal entry to reset once the amount
        // residual is reset
        // Python: `to_update_payments = self._get_to_update_payments(from_state='reconciled')`
        let to_update_payments = into_recs(
            recs.call("_get_to_update_payments", &[], &vals! {"from_state": "reconciled"}).await?,
            recs,
        )?;

        // Get the links between the payments and the moves they are no longer
        // reconciled with
        // Python: `moves_to_detach_per_payment = defaultdict(lambda: self.env['account.move'])`
        let mut moves_to_detach_per_payment: HashMap<Records, Records> = HashMap::new();
        for partial in recs.iter() {
            // The moves of both reconciled lines (e.g. an invoice and the
            // journal entry of a payment), at most 2 per partial
            // Python: `moves = (partial.debit_move_id | partial.credit_move_id).move_id`
            let moves = partial
                .recs("debit_move_id").await?
                .union_one(&partial.recs("credit_move_id").await?)?
                .mapped_recs("move_id").await?;
            // Python: `(payment := moves.origin_payment_id) and
            //          (linked_moves := (moves - payment.move_id) & payment.invoice_ids)`
            let payment = moves.mapped_recs("origin_payment_id").await?;
            if payment.is_empty() {
                continue;
            }
            let linked_moves = moves
                .difference(&payment.mapped_recs("move_id").await?)?
                .intersect(&payment.mapped_recs("invoice_ids").await?)?;
            if linked_moves.is_empty() {
                continue;
            }
            // Python: `moves_to_detach_per_payment[payment] |= linked_moves`
            let entry = moves_to_detach_per_payment
                .entry(payment)
                .or_insert_with(|| recs.model("account.move"));
            let merged = entry.union_one(&linked_moves)?;
            *entry = merged;
        }

        // Retrieve the CABA entries to reverse.
        // Python: `moves_to_reverse = self.env['account.move'].search([('tax_cash_basis_rec_id', 'in', self.ids)])`
        let moves_model = recs.model("account.move");
        let domain = Value::from_vec(vec![Value::Tuple(vec![
            v!("tax_cash_basis_rec_id"),
            v!("in"),
            Value::from_vec(super::ids_list_value_of(recs)),
        ])]);
        let mut moves_to_reverse = moves_model.search(&domain, 0, None, None).await?;
        // Same for the exchange difference entries.
        // Python: `moves_to_reverse += self.exchange_move_id`
        moves_to_reverse = moves_to_reverse.concat_one(&recs.mapped_recs("exchange_move_id").await?)?;

        // Retrieve the matching number to unlink
        // Python: `full_to_unlink = self.full_reconcile_id`
        let full_to_unlink = recs.mapped_recs("full_reconcile_id").await?;

        // if the move is draft and can be removed, there is no need to update
        // the matching number
        // Python: `all_reconciled = self.debit_move_id + self.credit_move_id`
        let all_reconciled = recs
            .mapped_recs("debit_move_id").await?
            .concat_one(&recs.mapped_recs("credit_move_id").await?)?;

        // Reverse or unlink CABA/exchange move entries.
        if !moves_to_reverse.is_empty() {
            let mut default_values_list: Vec<Object> = Vec::new();
            for move_rec in moves_to_reverse.iter() {
                // Python: `has_tax = move._affect_tax_report()`
                let has_tax = ret_value(
                    move_rec.call("_affect_tax_report", &[], &Object::new()).await?,
                    "account.move._affect_tax_report",
                )?;
                // Keep the reversal in the origin's period
                let move_date = move_rec.get("date").await?;
                let mut reversal_date = move_date.clone();
                // Python: `if lock_dates := move._get_violated_lock_dates(move.date, has_tax):`
                let lock_dates = ret_value(
                    move_rec.call("_get_violated_lock_dates", &[move_date, has_tax], &Object::new()).await?,
                    "account.move._get_violated_lock_dates",
                )?;
                if lock_dates.is_truthy() {
                    // Python: `reversal_date = lock_dates[-1][0] + timedelta(days=1)`
                    let count = lock_dates.len().unwrap_or(0);
                    let last = lock_dates
                        .idx(count.checked_sub(1).ok_or_else(|| OdooError::internal("empty lock dates"))?)
                        .ok_or_else(|| OdooError::internal("empty lock dates"))?;
                    let date = last
                        .idx(0)
                        .and_then(Value::as_date)
                        .ok_or_else(|| OdooError::internal("the violated lock date is not a date"))?;
                    let next_day = date
                        .checked_add_signed(chrono::Duration::days(1))
                        .ok_or_else(|| OdooError::internal("date overflow computing the reversal date"))?;
                    reversal_date = Value::from(next_day);
                }
                // Python: `default_values_list.append({
                //     'date': reversal_date,
                //     'ref': move.env._('Reversal of: %s', move.name),
                // })`
                let name = move_rec.get("name").await?;
                default_values_list.push(vals! {
                    "date": reversal_date,
                    "ref": format!("Reversal of: {name}"),
                });
            }
            // Python: `moves_to_reverse._unlink_or_reverse(default_values_list=default_values_list)`
            moves_to_reverse
                .call(
                    "_unlink_or_reverse",
                    &[],
                    &vals! {"default_values_list": Value::from_vec(default_values_list)},
                )
                .await?;
        }

        // Unlink partials before doing anything else to avoid 'Record has
        // already been deleted' due to the recursion.
        // Python: `res = super().unlink()`
        let res = cx.call_super(recs, args, kwargs).await?;

        // Remove the matching numbers before reversing the moves to avoid
        // trying to remove the full twice.
        // Python: `full_to_unlink.unlink()` (through the dispatch, so the
        // account.full.reconcile override runs)
        full_to_unlink.call("unlink", &[], &Object::new()).await?;

        for (payment, moves) in moves_to_detach_per_payment {
            // Keep the link with the moves still reconciled with the payment
            // through another partial
            // Python: `lines = payment.move_id.line_ids`
            let lines = payment.recs("move_id").await?.recs("line_ids").await?;
            // Python: `still_reconciled_moves = (
            //     lines.matched_debit_ids.debit_move_id | lines.matched_credit_ids.credit_move_id
            // ).move_id`
            let still_reconciled_moves = lines
                .mapped_recs("matched_debit_ids").await?
                .mapped_recs("debit_move_id").await?
                .union_one(
                    &lines.mapped_recs("matched_credit_ids").await?.mapped_recs("credit_move_id").await?,
                )?
                .mapped_recs("move_id").await?;
            // Python: `payment.invoice_ids -= (moves - still_reconciled_moves)`
            let still = moves.difference(&still_reconciled_moves)?;
            let invoice_ids = payment.recs("invoice_ids").await?;
            let updated = invoice_ids.difference(&still)?;
            payment.set("invoice_ids", rec_ids_value_of(&updated)?).await?;
        }

        // Python: `all_reconciled = all_reconciled.exists()`
        let all_reconciled = all_reconciled.exists().await?;
        // Python: `self._update_matching_number(all_reconciled)`
        recs.call("_update_matching_number", &[rec_ids_value_of(&all_reconciled)?], &Object::new()).await?;
        // Python: `to_update_payments.state = 'paid'`
        to_update_payments.set("state", v!("paid")).await?;
        Ok(res)
    }
}

odoo_orm::method! {
    /// `create(self, vals_list)` (account_partial_reconcile.py:172,
    /// `@api.model_create_multi`). OVERRIDE to flip the states of the payments
    /// the new partials complete and to refresh the matching numbers.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _vals_list: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        // Python: `partials = super().create(vals_list)`
        let partials = into_recs(cx.call_super(recs, args, kwargs).await?, recs)?;
        // Python: `partials._get_to_update_payments(from_state='paid').state = 'reconciled'`
        let to_update = into_recs(
            recs.call("_get_to_update_payments", &[], &vals! {"from_state": "paid"}).await?,
            recs,
        )?;
        to_update.set("state", v!("reconciled")).await?;
        // Python: `self._update_matching_number(partials.debit_move_id + partials.credit_move_id)`
        let amls = partials
            .mapped_recs("debit_move_id").await?
            .concat_one(&partials.mapped_recs("credit_move_id").await?)?;
        recs.call("_update_matching_number", &[rec_ids_value_of(&amls)?], &Object::new()).await?;
        Ok(Ret::Records(partials))
    }
}

odoo_orm::method! {
    /// `_get_to_update_payments(self, from_state)` (account_partial_reconcile.py:179):
    /// the payments whose state must be flipped when the partials of ``self``
    /// appear or disappear. A payment is kept when the amount of one of its
    /// partials is exactly the payment amount, or when the amounts of the
    /// partials of an invoice group cover the payment amount.
    pub async fn _get_to_update_payments(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let from_state: String = p.get("from_state", String::new())?;
        p.done()?;

        let mut to_update: Vec<Records> = Vec::new();
        // Python: `group_payments = defaultdict(float)`
        let mut group_payments: HashMap<Records, f64> = HashMap::new();
        // Python: `moves_in_group_payment = list()`
        let mut moves_in_group_payment: Vec<Records> = Vec::new();
        for partial in recs.iter() {
            // Python: `matched_payments =
            //     (partial.credit_move_id | partial.debit_move_id).move_id.matched_payment_ids`
            let matched_payments = partial
                .recs("credit_move_id").await?
                .union_one(&partial.recs("debit_move_id").await?)?
                .mapped_recs("move_id").await?
                .mapped_recs("matched_payment_ids").await?;
            // Python: `to_check_payments = matched_payments.filtered(
            //     lambda payment: not payment.outstanding_account_id and payment.state == from_state)`
            let to_check_payments = matched_payments
                .filtered(|payment| {
                    let from_state = from_state.clone();
                    Box::pin(async move {
                        Ok(payment.recs("outstanding_account_id").await?.is_empty()
                            && payment.get("state").await? == Value::from(from_state.as_str()))
                    })
                })
                .await?;

            // Python: `amount` is bound inside the loop; the group-payment
            // block below only runs when exactly one payment was checked, so
            // it is bound there.
            let mut amount: Option<f64> = None;
            for payment in to_check_payments.iter() {
                amount = Some(if payment.get("payment_type").await? == v!("inbound") {
                    val_f64(&partial.get("debit_amount_currency").await?, "partial.debit_amount_currency")?
                } else {
                    -val_f64(&partial.get("credit_amount_currency").await?, "partial.credit_amount_currency")?
                });
                // Python: `if not payment.currency_id.compare_amounts(payment.amount_signed, amount):`
                let compare = val_f64(
                    &ret_value(
                        payment
                            .recs("currency_id").await?
                            .call(
                                "compare_amounts",
                                &[payment.get("amount_signed").await?, Value::from(amount.unwrap_or_default())],
                                &Object::new(),
                            )
                            .await?,
                        "res.currency.compare_amounts",
                    )?,
                    "res.currency.compare_amounts",
                )?;
                if compare == 0.0 {
                    to_update.push(payment.clone());
                    break;
                }
            }

            // Group payments are not handled because the partial amount never
            // matches the payment amount. It matches the invoice amount
            // instead. If the partial amount matches the amount of an invoice
            // linked to a group payment, the payment is set aside to
            // potentially be set as "to update" when the total amount of the
            // group payment will be covered.
            if to_check_payments.len() == 1
                && !to_update.iter().any(|updated| updated == &to_check_payments)
            {
                let invoice_ids = to_check_payments.recs("invoice_ids").await?;
                if invoice_ids.len() > 1 {
                    let amount = amount
                        .ok_or_else(|| OdooError::internal("no amount was bound for the checked payment"))?;
                    // Python: `moves := to_check_payments.invoice_ids.filtered(
                    //     lambda m: m not in moves_in_group_payment
                    //               and not to_check_payments.currency_id.compare_amounts(
                    //                   m.amount_total_signed, amount))`
                    let moves = invoice_ids
                        .filtered(|m| {
                            let to_check_payments = to_check_payments.clone();
                            let moves_in_group_payment = moves_in_group_payment.clone();
                            Box::pin(async move {
                                if moves_in_group_payment.iter().any(|seen| seen == m) {
                                    return Ok(false);
                                }
                                let compare = val_f64(
                                    &ret_value(
                                        to_check_payments
                                            .recs("currency_id").await?
                                            .call(
                                                "compare_amounts",
                                                &[m.get("amount_total_signed").await?, Value::from(amount)],
                                                &Object::new(),
                                            )
                                            .await?,
                                        "res.currency.compare_amounts",
                                    )?,
                                    "res.currency.compare_amounts",
                                )?;
                                Ok(compare == 0.0)
                            })
                        })
                        .await?;
                    if !moves.is_empty() {
                        // Python: `moves_in_group_payment.append(moves[0])`
                        moves_in_group_payment.push(moves.at(0)?);
                        // Python: `group_payments[to_check_payments] += amount`
                        let entry = group_payments.entry(to_check_payments.clone()).or_insert(0.0);
                        *entry += amount;
                        let total = entry.clone();
                        // Python: `if not to_check_payments.currency_id.compare_amounts(
                        //              to_check_payments.amount_signed, group_payments[to_check_payments]):`
                        let compare = val_f64(
                            &ret_value(
                                to_check_payments
                                    .recs("currency_id").await?
                                    .call(
                                        "compare_amounts",
                                        &[to_check_payments.get("amount_signed").await?, Value::from(total)],
                                        &Object::new(),
                                    )
                                    .await?,
                                "res.currency.compare_amounts",
                            )?,
                            "res.currency.compare_amounts",
                        )?;
                        if compare == 0.0 {
                            to_update.push(to_check_payments.clone());
                        }
                    }
                }
            }
        }
        // Python: `return self.env['account.payment'].union(to_update)`
        let payments = recs.model("account.payment");
        Ok(Ret::Records(payments.union(to_update)?))
    }
}

odoo_orm::method! {
    /// `_update_matching_number(self, amls)` (account_partial_reconcile.py:209,
    /// `@api.model`): (re)compute the matching number of all the reconciled
    /// lines reachable from ``amls``.
    pub async fn _update_matching_number(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let amls_arg: Value = p.get("amls", Value::Null)?;
        p.done()?;
        // Python: `amls = amls._all_reconciled_lines()`
        let amls_model = recs.model("account.move.line");
        let amls = into_recs(
            amls_model.call("_all_reconciled_lines", &[amls_arg], &Object::new()).await?,
            &amls_model,
        )?;
        // Python: `all_partials = amls.matched_debit_ids | amls.matched_credit_ids`
        let all_partials = amls
            .mapped_recs("matched_debit_ids").await?
            .union_one(&amls.mapped_recs("matched_credit_ids").await?)?;

        // The matchings form a set of graphs, which can be numbered: this is
        // the matching number. We iterate on each edge of the graphs, giving
        // it a number (min of its edge ids). By iterating, we either simply
        // add a node (move line) to the graph and asign the number to it or we
        // merge the two graphs. At the end, we have an index for the number to
        // assign of all lines.
        // Python: `for partial in all_partials.sorted('id'):`
        let sorted_partials = all_partials.sorted(Some("id"), false).await?;
        let matchings = matchings_number_graph(&sorted_partials).await?;
        let number2lines = matchings.number2lines;

        // Python: `amls.flush_recordset(['full_reconcile_id'])`
        amls.flush_recordset(Some(&["full_reconcile_id"])).await?;
        // Python:
        // `self.env.cr.execute_values(sql.SQL(UPDATE_MATCHING_NUMBER_SQL),
        //                             list(number2lines.items()), page_size=1000)`
        execute_values_pages(recs, &number2lines).await?;

        // Python: `processed_amls = self.env['account.move.line'].browse(
        //              [_id for ids in number2lines.values() for _id in ids])`
        let processed_ids: Vec<Id> =
            number2lines.values().flatten().map(|line_id| Id::Db(*line_id)).collect();
        let processed_amls = amls_model.browse(processed_ids);
        // Python: `processed_amls.invalidate_recordset(['matching_number'])`
        processed_amls.invalidate_recordset(Some(&["matching_number"]), true).await?;
        // Python: `(amls - processed_amls).matching_number = False`
        let remaining = amls.difference(&processed_amls)?;
        remaining.set("matching_number", Value::Bool(false)).await?;
        Ok(Ret::None)
    }
}

/// The two maps the numbering loop builds (account_partial_reconcile.py:219):
/// `number2lines` maps each graph number (the id of its first partial) to the
/// ids of its move lines, `line2number` maps each line id to its graph number.
/// The Python dicts keep their insertion order (`number2lines` feeds the
/// `VALUES` rows); the port keeps it too.
pub(crate) struct MatchingsGraph {
    pub number2lines: OrderedIdMap<Vec<i64>>,
    /// Python drops the map after the loop (only `number2lines` feeds the
    /// UPDATE); the port keeps it for the unit tests of the loop.
    #[allow(dead_code)]
    pub line2number: HashMap<i64, i64>,
}

/// Python `recordset.id`: the database id of a singleton, `None` for an empty
/// recordset.
fn db_id_of(recs: &Records) -> Option<i64> {
    recs.ids().first().and_then(Id::as_i64)
}

fn missing_id_error(what: &str) -> OdooError {
    OdooError::internal(format!("{what} must be a saved record to build the matching numbers"))
}

/// The numbering loop of `_update_matching_number` (account_partial_reconcile.py:221-240):
/// walk the partials in id order and either create a new graph, add a line to
/// one, or merge two graphs.
pub(crate) async fn matchings_number_graph(all_partials: &Records) -> OdooResult<MatchingsGraph> {
    let mut number2lines: OrderedIdMap<Vec<i64>> = OrderedIdMap::new();
    let mut line2number: HashMap<i64, i64> = HashMap::new();
    // Python truthiness of a number: `0` is falsy like a missing entry.
    let truthy = |value: Option<i64>| value.is_some_and(|number| number != 0);

    for partial in all_partials.iter() {
        let partial_id = partial
            .id()?
            .as_i64()
            .ok_or_else(|| missing_id_error("the partial"))?;
        let debit_id = db_id_of(&partial.recs("debit_move_id").await?);
        let credit_id = db_id_of(&partial.recs("credit_move_id").await?);
        let debit_min_id = debit_id.and_then(|id| line2number.get(&id).copied());
        let credit_min_id = credit_id.and_then(|id| line2number.get(&id).copied());

        if truthy(debit_min_id) && truthy(credit_min_id) {
            // merging the 2 graph into the one with smalles number
            let (debit_min_id, credit_min_id) = (debit_min_id.unwrap(), credit_min_id.unwrap());
            if debit_min_id != credit_min_id {
                let min_min_id = debit_min_id.min(credit_min_id);
                let max_min_id = debit_min_id.max(credit_min_id);
                let moved = number2lines
                    .get(max_min_id)
                    .ok_or_else(|| OdooError::internal(format!("KeyError: {max_min_id}")))?
                    .clone();
                for line_id in moved {
                    line2number.insert(line_id, min_min_id);
                }
                let popped = number2lines
                    .shift_remove(max_min_id)
                    .ok_or_else(|| OdooError::internal(format!("KeyError: {max_min_id}")))?;
                number2lines
                    .get_mut(min_min_id)
                    .ok_or_else(|| OdooError::internal(format!("KeyError: {min_min_id}")))?
                    .extend(popped);
            }
        } else if truthy(debit_min_id) {
            // adding a new node to a graph
            let debit_min_id = debit_min_id.unwrap();
            let credit_id = credit_id.ok_or_else(|| missing_id_error("the partial's credit_move_id"))?;
            number2lines
                .get_mut(debit_min_id)
                .ok_or_else(|| OdooError::internal(format!("KeyError: {debit_min_id}")))?
                .push(credit_id);
            line2number.insert(credit_id, debit_min_id);
        } else if truthy(credit_min_id) {
            // adding a new node to a graph
            let credit_min_id = credit_min_id.unwrap();
            let debit_id = debit_id.ok_or_else(|| missing_id_error("the partial's debit_move_id"))?;
            number2lines
                .get_mut(credit_min_id)
                .ok_or_else(|| OdooError::internal(format!("KeyError: {credit_min_id}")))?
                .push(debit_id);
            line2number.insert(debit_id, credit_min_id);
        } else {
            // creating a new graph
            let debit_id = debit_id.ok_or_else(|| missing_id_error("the partial's debit_move_id"))?;
            let credit_id = credit_id.ok_or_else(|| missing_id_error("the partial's credit_move_id"))?;
            number2lines.insert(partial_id, vec![debit_id, credit_id]);
            line2number.insert(debit_id, partial_id);
            line2number.insert(credit_id, partial_id);
        }
    }
    Ok(MatchingsGraph { number2lines, line2number })
}

/// The template of the UPDATE of the matching numbers
/// (account_partial_reconcile.py:243-251). Python wraps it in
/// `sql.SQL(...)`; the port keeps the same text as a plain string.
const UPDATE_MATCHING_NUMBER_SQL: &str = "
UPDATE account_move_line l
   SET matching_number = CASE
           WHEN l.full_reconcile_id IS NOT NULL THEN l.full_reconcile_id::text
           ELSE 'P' || source.number
       END
  FROM (VALUES %s) AS source(number, ids)
 WHERE l.id = ANY(source.ids)
";

/// `self.env.cr.execute_values(sql.SQL(UPDATE_MATCHING_NUMBER_SQL),
/// list(number2lines.items()), page_size=1000)` (account_partial_reconcile.py:243).
/// The port's `Cursor` has no `execute_values`: the `(number, ids)` rows are
/// rendered with the same literal renderer psycopg2 uses (`render_literal`),
/// joined into `VALUES` pages of 1000 rows, and one statement runs per page.
async fn execute_values_pages(recs: &Records, number2lines: &OrderedIdMap<Vec<i64>>) -> OdooResult<()> {
    const PAGE_SIZE: usize = 1000;
    let rows: Vec<String> = number2lines
        .iter()
        .map(|(number, ids)| {
            odoo::sql_db::render_literal(&Value::Tuple(vec![
                Value::Int(number),
                Value::from_vec(ids.iter().map(|line_id| Value::Int(*line_id)).collect::<Vec<_>>()),
            ]))
        })
        .collect();
    for page in rows.chunks(PAGE_SIZE) {
        // The template holds exactly one `%s`, for the rows of the page.
        let sql = UPDATE_MATCHING_NUMBER_SQL.replace("%s", &page.join(", "));
        recs.env().cr().execute_raw(sql).await?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use odoo::sql_db::Cursor;
    use odoo_orm::addon::ModelDef;
    use odoo_orm::environments::Environment;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::method::Method;
    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
    use odoo_orm::registry::Registry;

    use super::*;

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

    /// A minimal class with the given fields (set up), for the comodels.
    fn stub_class(name: &str, fields: Vec<FieldDef>) -> ModelClass {
        let mut class = ModelClass::new(name, ModelMeta::new(name));
        for field in fields {
            class.fields.insert(field.name.clone(), defined(name, field));
        }
        class.fields.insert("id".to_string(), defined(name, FieldDef::id()));
        install(class, Vec::new())
    }

    /// The unit's model class, with its fields set up and its methods
    /// installed over the base ones.
    fn partial_class() -> ModelClass {
        let mut class = ModelClass::new("account.partial.reconcile", super::super::AccountPartialReconcile.meta());
        for field in super::super::AccountPartialReconcile.fields() {
            class.fields.insert(field.name.clone(), defined("account.partial.reconcile", field));
        }
        class.fields
            .insert("id".to_string(), defined("account.partial.reconcile", FieldDef::id()));
        install(class, super::super::AccountPartialReconcile.methods())
    }

    odoo_orm::method! {
        /// The test stub of `account.move.line._all_reconciled_lines` (unit
        /// account-mdl-account_move_line_2): returns the lines given as
        /// arguments, standing for the graph walk of the Python version.
        async fn _all_reconciled_lines_stub(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let mut p = Params::new(args, kwargs);
            let amls: Value = p.get("amls", Value::Null)?;
            p.done()?;
            Ok(Ret::Records(recs.browse(super::super::ids_of_value(&amls))))
        }
    }

    /// A registry with the partial model and the stubs its methods touch, on
    /// a null-cursor superuser environment (every statement succeeds and
    /// queries return no rows; the tests exercise control flow, not SQL).
    fn test_env(context: Object) -> Environment {
        let mut registry = Registry::init("test_db", Vec::new());
        registry.set_model("account.partial.reconcile", Arc::new(partial_class()));
        registry.set_model(
            "account.move.line",
            Arc::new(install(
                stub_class(
                    "account.move.line",
                    vec![
                        FieldDef::char("matching_number"),
                        FieldDef::many2one("full_reconcile_id", "account.full.reconcile"),
                        FieldDef::one2many("matched_debit_ids", "account.partial.reconcile", "debit_move_id"),
                        FieldDef::one2many("matched_credit_ids", "account.partial.reconcile", "credit_move_id"),
                        // the log-access columns the write path maintains
                        FieldDef::many2one("create_uid", "res.users"),
                        FieldDef::datetime("create_date"),
                        FieldDef::many2one("write_uid", "res.users"),
                        FieldDef::datetime("write_date"),
                    ],
                ),
                vec![Method::new("_all_reconciled_lines", _all_reconciled_lines_stub)],
            )),
        );
        registry.set_model(
            "account.move",
            Arc::new(stub_class("account.move", vec![FieldDef::char("name"), FieldDef::date("date")])),
        );
        registry.set_model(
            "account.full.reconcile",
            Arc::new(stub_class("account.full.reconcile", vec![])),
        );
        registry.set_model("res.users", Arc::new(stub_class("res.users", vec![FieldDef::char("name")])));
        registry.set_model("res.company", Arc::new(stub_class("res.company", vec![FieldDef::char("name")])));
        registry.set_model("res.currency", Arc::new(stub_class("res.currency", vec![FieldDef::char("name")])));
        registry.set_model("account.account", Arc::new(stub_class("account.account", vec![FieldDef::char("name")])));
        registry.set_model("account.tax", Arc::new(stub_class("account.tax", vec![FieldDef::char("name")])));
        registry.set_model(
            "account.payment",
            Arc::new(stub_class(
                "account.payment",
                vec![
                    FieldDef::selection(
                        "payment_type",
                        odoo_orm::fields::SelectionSpec::Static(vec![
                            ("outbound".into(), "Send Money".into()),
                            ("inbound".into(), "Receive Money".into()),
                        ]),
                    ),
                    FieldDef::char("state"),
                    FieldDef::monetary("amount_signed", "currency_id"),
                    FieldDef::many2one("currency_id", "res.currency"),
                    FieldDef::many2one("outstanding_account_id", "account.account"),
                    FieldDef::many2many("invoice_ids", "account.move", "account_move_account_payment_rel", "account_payment_id", "account_move_id"),
                ],
            )),
        );
        Environment::new(Cursor::null("test_db"), odoo::init::SUPERUSER_ID, context, true, Arc::new(registry))
            .expect("environment")
    }

    /// A partial record with its two move-line ids cached.
    async fn partial(env: &Environment, id: i64, debit_id: i64, credit_id: i64) -> Records {
        let partial = env.model("account.partial.reconcile").browse(vec![Id::Db(id)]);
        partial
            .update_cache(vals! {"debit_move_id": v!(debit_id), "credit_move_id": v!(credit_id)}, false)
            .await
            .expect("seed the cache");
        partial
    }

    /// The numbering loop (account_partial_reconcile.py:221-240): a chain of
    /// partials shares one graph numbered by its first partial.
    #[tokio::test]
    async fn test_matchings_number_graph_builds_one_graph_per_chain() {
        let env = test_env(Object::new());
        let partials = env.model("account.partial.reconcile");
        // partial 11 links lines 1-2, partial 12 links lines 2-3
        let chain = partials
            .union(vec![
                partial(&env, 11, 1, 2).await,
                partial(&env, 12, 2, 3).await,
            ])
            .expect("union");
        let graph = matchings_number_graph(&chain).await.expect("graph");
        assert_eq!(graph.number2lines.len(), 1);
        assert_eq!(graph.number2lines.get(11), Some(&vec![1, 2, 3]));
        assert_eq!(graph.line2number.get(&1), Some(&11));
        assert_eq!(graph.line2number.get(&2), Some(&11));
        assert_eq!(graph.line2number.get(&3), Some(&11));
    }

    /// Two graphs joined by a later partial merge into the one with the
    /// smallest number (account_partial_reconcile.py:224-230).
    #[tokio::test]
    async fn test_matchings_number_graph_merges_two_graphs() {
        let env = test_env(Object::new());
        let partials = env.model("account.partial.reconcile");
        let chain = partials
            .union(vec![
                partial(&env, 21, 1, 2).await,
                partial(&env, 22, 3, 4).await,
                partial(&env, 23, 2, 3).await,
            ])
            .expect("union");
        let graph = matchings_number_graph(&chain).await.expect("graph");
        assert_eq!(graph.number2lines.len(), 1);
        assert_eq!(graph.number2lines.get(21), Some(&vec![1, 2, 3, 4]));
        assert!(graph.number2lines.get(22).is_none());
        for line_id in [1, 2, 3, 4] {
            assert_eq!(graph.line2number.get(&line_id), Some(&21), "line {line_id}");
        }
    }

    /// Two independent partials give two independent graphs.
    #[tokio::test]
    async fn test_matchings_number_graph_keeps_independent_graphs() {
        let env = test_env(Object::new());
        let partials = env.model("account.partial.reconcile");
        let chain = partials
            .union(vec![
                partial(&env, 31, 1, 2).await,
                partial(&env, 32, 3, 4).await,
            ])
            .expect("union");
        let graph = matchings_number_graph(&chain).await.expect("graph");
        assert_eq!(graph.number2lines.len(), 2);
        assert_eq!(graph.number2lines.get(31), Some(&vec![1, 2]));
        assert_eq!(graph.number2lines.get(32), Some(&vec![3, 4]));
        assert_eq!(graph.line2number.get(&2), Some(&31));
        assert_eq!(graph.line2number.get(&3), Some(&32));
    }

    /// The `VALUES` rows are rendered the way psycopg2's `execute_values`
    /// renders `(number, ids)` items, into pages of 1000 rows, and the UPDATE
    /// keeps the Python text (account_partial_reconcile.py:243-251).
    #[tokio::test]
    async fn test_execute_values_pages_renders_the_update() {
        let env = test_env(Object::new());
        let recs = env.model("account.partial.reconcile");
        let mut number2lines: OrderedIdMap<Vec<i64>> = OrderedIdMap::new();
        number2lines.insert(11, vec![1, 2, 3]);
        number2lines.insert(12, vec![4]);
        execute_values_pages(&recs, &number2lines).await.expect("execute_values_pages");
        let sql = env.cr().last_query().await.expect("the last query");
        assert!(sql.contains("FROM (VALUES (11, ARRAY[1, 2, 3]), (12, ARRAY[4])) AS source(number, ids)"), "{sql}");
        assert!(sql.contains("WHEN l.full_reconcile_id IS NOT NULL THEN l.full_reconcile_id::text"), "{sql}");
        assert!(sql.contains("ELSE 'P' || source.number"), "{sql}");
        assert!(sql.contains("WHERE l.id = ANY(source.ids)"), "{sql}");

        // more than 1000 rows: one statement per page of 1000; the last query
        // is the second page, holding the remaining row
        let mut big: OrderedIdMap<Vec<i64>> = OrderedIdMap::new();
        for number in 1..=1001i64 {
            big.insert(number, vec![number]);
        }
        execute_values_pages(&recs, &big).await.expect("execute_values_pages (2 pages)");
        let sql = env.cr().last_query().await.expect("the last query");
        assert!(sql.contains("(1001, ARRAY[1001])"), "{sql}");
        assert!(!sql.contains("(1, ARRAY[1])"), "the first page must not be in the last statement");
    }

    /// `_update_matching_number` on a null cursor: the reachable lines are
    /// numbered, the UPDATE carries the graph of the partial, and the lines
    /// outside any graph are reset (account_partial_reconcile.py:210-253).
    #[tokio::test]
    async fn test_update_matching_number_runs_on_the_null_cursor() {
        let env = test_env(Object::new());
        let recs = env.model("account.partial.reconcile");
        // partial 11 links the move lines 1 and 2; line 1 is reconciled
        // through it, line 3 is passed along but belongs to no graph
        partial(&env, 11, 1, 2).await;
        let line1 = env.model("account.move.line").browse(vec![Id::Db(1)]);
        line1.update_cache(vals! {"matched_debit_ids": v!([11])}, false).await.expect("seed the cache");
        let line3 = env.model("account.move.line").browse(vec![Id::Db(3)]);
        let amls = line1.concat_one(&line3).expect("concat");

        let ret = recs
            .call("_update_matching_number", &[rec_ids_value_of(&amls).expect("ids")], &Object::new())
            .await
            .expect("_update_matching_number");
        assert!(matches!(ret, Ret::None));
        // the UPDATE ran with the graph of partial 11
        let sql = env.cr().last_query().await.expect("the last query");
        assert!(sql.contains("(11, ARRAY[1, 2])"), "{sql}");
        // the line outside any graph was reset, the processed one was not
        assert_eq!(line3.get("matching_number").await.expect("matching_number"), Value::Bool(false));
    }
}
