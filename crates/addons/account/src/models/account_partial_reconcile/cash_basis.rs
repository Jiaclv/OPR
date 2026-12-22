//! Port of `odoo/addons/account/models/account_partial_reconcile.py`
//! lines 256-747: the reconciliation methods of `account.partial.reconcile` --
//! the tax cash-basis values collection, the preparation of the cash-basis
//! journal item values, the grouping keys and the draft cash-basis snapshot.
//! `_create_tax_cash_basis_moves` lives in the [`create_moves`] submodule, cut
//! by topic like the Python's sections
//! (unit account-mdl-account_partial_reconcile).

#[path = "create_moves.rs"]
mod create_moves;

use odoo::prelude::*;

use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;

use super::{
    command_triple, ids_list_value_of, ids_of_value, into_recs, m2o_id_value, rec_ids_value_of,
    ret_value, val_f64, OrderedIdMap,
};

pub(crate) use create_moves::_create_tax_cash_basis_moves;

// ---------------------------------------------------------------------------
// The values collected for one move (account_partial_reconcile.py:260-375).
// ---------------------------------------------------------------------------

/// The values of one partial of the cash-basis collection (the Python
/// `partial_vals` dict of account_partial_reconcile.py:361-368; the two
/// recordsets cannot travel in a `Value`, so the port keeps them typed).
#[derive(Clone, PartialEq)]
pub(crate) struct PartialCashBasisValues {
    /// Python: `'partial': partial`.
    pub partial: Records,
    /// Python: `'percentage': percentage`.
    pub percentage: f64,
    /// Python: `'payment_rate': payment_rate`.
    pub payment_rate: f64,
    /// Python: `'both_move_posted': ...`.
    pub both_move_posted: bool,
    /// Python: `'payment_date': payment_date` (a `date` value, possibly falsy).
    pub payment_date: Value,
    /// Python: `'counterpart_move': counterpart_move`.
    pub counterpart_move: Records,
}

/// The values collected for one move: the dict returned by
/// `account.move._collect_tax_cash_basis_values()` plus the `partials` entries
/// the Python version appends to it. The record entries of that dict (`move`,
/// the lines of `to_process_lines`, `currency`) travel as ids through the
/// dynamic call (ORM contract S14) and are browsed back here.
pub(crate) struct MoveCashBasisValues {
    /// Python: `move_values['move']` (`move` is a Rust keyword, hence the
    /// field name).
    pub move_record: Records,
    /// Python: `move_values['to_process_lines']` -- `(caba_treatment, line)` pairs.
    pub to_process_lines: Vec<(Value, Records)>,
    /// The raw dict as returned (its `move`, `to_process_lines` and `currency`
    /// entries stay in the id form; `currency` is read back through
    /// [`entry_currency`] like the percentage computation does).
    pub values: Object,
    /// Python: `move_values['partials']`.
    pub partials: Vec<PartialCashBasisValues>,
}

impl MoveCashBasisValues {
    /// Browse back the record entries of the dict returned by
    /// `account.move._collect_tax_cash_basis_values()`.
    async fn parse(recs: &Records, move_rec: &Records, values: Object) -> OdooResult<MoveCashBasisValues> {
        let mut to_process_lines = Vec::new();
        if let Some(pairs) = values.get("to_process_lines").and_then(Value::as_slice) {
            for pair in pairs {
                let aml_type = pair.idx(0).cloned().unwrap_or(Value::Null);
                let line_ids = pair.idx(1).and_then(Value::to_ids).unwrap_or_default();
                to_process_lines.push((aml_type, recs.model("account.move.line").browse(line_ids)));
            }
        }
        let move_ids = values.get("move").and_then(Value::to_ids).unwrap_or_default();
        let move_record =
            if move_ids.is_empty() { move_rec.clone() } else { recs.model("account.move").browse(move_ids) };
        Ok(MoveCashBasisValues { move_record, to_process_lines, values, partials: Vec::new() })
    }
}

/// Python `recordset.id`: the database id of a singleton; an internal error for
/// an empty or not-yet-saved recordset (the callers need a real id).
pub(crate) fn rec_db_id(recs: &Records) -> OdooResult<i64> {
    recs.id()?
        .as_i64()
        .ok_or_else(|| OdooError::internal(format!("{}.{} must be a saved record", recs.model_name(), "")))
}

/// `move.is_invoice(include_receipts=True)` (account_partial_reconcile.py:290).
async fn is_invoice_with_receipts(move_rec: &Records) -> OdooResult<bool> {
    let ret = ret_value(
        move_rec.call("is_invoice", &[], &vals! {"include_receipts": true}).await?,
        "account.move.is_invoice",
    )?;
    Ok(ret.is_truthy())
}

// ---------------------------------------------------------------------------
// RECONCILIATION METHODS (account_partial_reconcile.py:256-375).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_collect_tax_cash_basis_values(self)` (account_partial_reconcile.py:260):
    /// collect all information needed to create the tax cash basis journal
    /// entries on the current partials.
    ///
    /// :return: A dictionary mapping each move_id to the result of
    ///     'account_move._collect_tax_cash_basis_values'. Also, add the
    ///     'partials' keys being a list of dictionary, one for each partial to
    ///     process (see the Python docstring for the details).
    ///
    /// The dynamic-call face returns the dict with the ids in place of the
    /// recordsets (ORM contract S14); the in-unit callers use
    /// [`collect_tax_cash_basis_values_impl`], which keeps the records typed.
    pub async fn _collect_tax_cash_basis_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let per_move = collect_tax_cash_basis_values_impl(recs).await?;
        let mut out = Object::new();
        for (move_id, entry) in per_move.iter() {
            let mut values = entry.values.clone();
            values.insert("move".to_string(), Value::Int(move_id));
            values.insert(
                "partials".to_string(),
                Value::from_vec(
                    entry
                        .partials
                        .iter()
                        .map(|p| {
                            Value::from_pairs([
                                ("partial", rec_ids_value_of(&p.partial).unwrap_or(Value::Bool(false))),
                                ("percentage", v!(p.percentage)),
                                ("payment_rate", v!(p.payment_rate)),
                                ("both_move_posted", Value::from(p.both_move_posted)),
                                ("payment_date", p.payment_date.clone()),
                                ("counterpart_move", rec_ids_value_of(&p.counterpart_move).unwrap_or(Value::Bool(false))),
                            ])
                        })
                        .collect::<Vec<_>>(),
                ),
            );
            // The Python dict is keyed by move ids; the port keys it by their
            // string form, as JSON serialization does.
            out.insert(move_id.to_string(), Value::Object(values));
        }
        Ok(Ret::Value(Value::Object(out)))
    }
}

/// The body of `_collect_tax_cash_basis_values` (account_partial_reconcile.py:260).
pub(crate) async fn collect_tax_cash_basis_values_impl(recs: &Records)
    -> OdooResult<OrderedIdMap<MoveCashBasisValues>>
{
    let mut tax_cash_basis_values_per_move: OrderedIdMap<MoveCashBasisValues> = OrderedIdMap::new();

    if recs.is_empty() {
        return Ok(tax_cash_basis_values_per_move);
    }

    for partial in recs.iter() {
        let debit_move_line = partial.recs("debit_move_id").await?;
        let credit_move_line = partial.recs("credit_move_id").await?;
        for (field, counterpart_field) in [("debit", "credit"), ("credit", "debit")] {
            // Python: `move, counterpart_move =
            //     partial[f'{field}_move_id'].move_id, partial[f'{counterpart_field}_move_id'].move_id`
            let from_line = if field == "debit" { &debit_move_line } else { &credit_move_line };
            let other_line =
                if counterpart_field == "debit" { &debit_move_line } else { &credit_move_line };
            let move_rec = from_line.recs("move_id").await?;
            let counterpart_move = other_line.recs("move_id").await?;
            let move_id = rec_db_id(&move_rec)?;

            // Collect data about cash basis.
            // Python (280-283): the stored entry is reused when the move is
            // already in the map, else the per-move collection is called (it
            // is stored below, only once every check passed).
            let move_values: Object = match tax_cash_basis_values_per_move.get(move_id) {
                Some(entry) => entry.values.clone(),
                None => match move_rec.call("_collect_tax_cash_basis_values", &[], &Object::new()).await? {
                    Ret::Value(Value::Object(values)) if !values.is_empty() => values,
                    _ => continue, // Python: `if not move_values: continue` -- nothing to process on the move
                },
            };

            // CABA move should only be considered if at least one of the moves is not an invoice.
            if is_invoice_with_receipts(&move_rec).await? && is_invoice_with_receipts(&counterpart_move).await? {
                continue;
            }

            // Check the cash basis configuration only when at least one cash basis tax entry need to be created.
            // Python: `journal = partial.company_id.tax_cash_basis_journal_id`
            let company = partial.recs("company_id").await?;
            let journal = company.recs("tax_cash_basis_journal_id").await?;
            if journal.is_empty() {
                let display_name = company.get("display_name").await?;
                return Err(OdooError::user(format!(
                    "There is no tax cash basis journal defined for the '{}' company.\n\
                     Configure it in Accounting/Configuration/Settings",
                    display_name.to_string(),
                )));
            }

            let mut partial_amount = 0.0;
            let mut partial_amount_currency = 0.0;
            let mut rate_amount = 0.0;
            let mut rate_amount_currency = 0.0;
            let mut source_line: Option<Records> = None;
            let mut counterpart_line: Option<Records> = None;

            // Python: `if partial.debit_move_id.move_id == move:`
            if debit_move_line.recs("move_id").await? == move_rec {
                partial_amount += val_f64(&partial.get("amount").await?, "partial.amount")?;
                partial_amount_currency +=
                    val_f64(&partial.get("debit_amount_currency").await?, "partial.debit_amount_currency")?;
                rate_amount -=
                    val_f64(&credit_move_line.get("balance").await?, "credit_move_id.balance")?;
                rate_amount_currency -=
                    val_f64(&credit_move_line.get("amount_currency").await?, "credit_move_id.amount_currency")?;
                source_line = Some(debit_move_line.clone());
                counterpart_line = Some(credit_move_line.clone());
            }

            // Python: `if partial.credit_move_id.move_id == move:`
            if credit_move_line.recs("move_id").await? == move_rec {
                partial_amount += val_f64(&partial.get("amount").await?, "partial.amount")?;
                partial_amount_currency +=
                    val_f64(&partial.get("credit_amount_currency").await?, "partial.credit_amount_currency")?;
                rate_amount += val_f64(&debit_move_line.get("balance").await?, "debit_move_id.balance")?;
                rate_amount_currency +=
                    val_f64(&debit_move_line.get("amount_currency").await?, "debit_move_id.amount_currency")?;
                source_line = Some(credit_move_line.clone());
                counterpart_line = Some(debit_move_line.clone());
            }

            // Python raises NameError when neither line matched; the port the
            // equivalent internal error.
            let source_line = source_line
                .ok_or_else(|| OdooError::internal("source_line is unbound (no line of the partial belongs to the move)"))?;
            let counterpart_line = counterpart_line
                .ok_or_else(|| OdooError::internal("counterpart_line is unbound (no line of the partial belongs to the move)"))?;

            // Python: `payment_date = move.date if
            //     counterpart_line.move_id.is_invoice(include_receipts=True) else counterpart_line.date`
            let payment_date = if is_invoice_with_receipts(&counterpart_line.recs("move_id").await?).await? {
                move_rec.get("date").await?
            } else {
                counterpart_line.get("date").await?
            };

            let company_currency = move_rec.recs("company_id").await?.recs("currency_id").await?;
            let percentage;
            // Python: `if move_values['currency'] == move.company_id.currency_id:`
            if entry_currency(recs, &move_values)? == company_currency {
                // Ignore the exchange difference.
                // Python: `if move.company_currency_id.is_zero(partial_amount): continue`
                let zero = ret_value(
                    company_currency.call("is_zero", &[v!(partial_amount)], &Object::new()).await?,
                    "res.currency.is_zero",
                )?;
                if zero.is_truthy() {
                    continue;
                }
                // Percentage made on company's currency.
                let total_balance = val_f64(
                    move_values
                        .get("total_balance")
                        .ok_or_else(|| OdooError::internal("move_values['total_balance'] is missing"))?,
                    "move_values['total_balance']",
                )?;
                percentage = partial_amount / total_balance;
            } else {
                // Ignore the exchange difference.
                // Python: `if move.currency_id.is_zero(partial_amount_currency): continue`
                let move_currency = move_rec.recs("currency_id").await?;
                let zero = ret_value(
                    move_currency.call("is_zero", &[v!(partial_amount_currency)], &Object::new()).await?,
                    "res.currency.is_zero",
                )?;
                if zero.is_truthy() {
                    continue;
                }
                // Percentage made on foreign currency.
                let total_amount_currency = val_f64(
                    move_values
                        .get("total_amount_currency")
                        .ok_or_else(|| OdooError::internal("move_values['total_amount_currency'] is missing"))?,
                    "move_values['total_amount_currency']",
                )?;
                percentage = partial_amount_currency / total_amount_currency;
            }

            let payment_rate;
            // Python: `if source_line.currency_id != counterpart_line.currency_id:`
            if source_line.recs("currency_id").await? != counterpart_line.recs("currency_id").await? {
                // When the invoice and the payment are not sharing the same
                // foreign currency, the rate is computed on-the-fly using the
                // payment date.
                if let Some(forced_rate) = recs.env().context().get("forced_rate_from_register_payment") {
                    payment_rate = val_f64(forced_rate, "context['forced_rate_from_register_payment']")?;
                } else {
                    // Python: `self.env['res.currency']._get_conversion_rate(
                    //     counterpart_line.company_currency_id, source_line.currency_id,
                    //     counterpart_line.company_id, payment_date)`
                    let rate = ret_value(
                        recs.model("res.currency")
                            .call(
                                "_get_conversion_rate",
                                &[
                                    rec_ids_value_of(&counterpart_line.recs("company_currency_id").await?)?,
                                    rec_ids_value_of(&source_line.recs("currency_id").await?)?,
                                    rec_ids_value_of(&counterpart_line.recs("company_id").await?)?,
                                    payment_date.clone(),
                                ],
                                &Object::new(),
                            )
                            .await?,
                        "res.currency._get_conversion_rate",
                    )?;
                    payment_rate = val_f64(&rate, "_get_conversion_rate")?;
                }
            } else if rate_amount != 0.0 {
                // Python: `payment_rate = rate_amount_currency / rate_amount`
                payment_rate = rate_amount_currency / rate_amount;
            } else {
                payment_rate = 0.0;
            }

            // Python (359): `tax_cash_basis_values_per_move[move.id] = move_values`
            // -- the fresh dict is stored here only, after every check.
            if !tax_cash_basis_values_per_move.contains_key(move_id) {
                let entry = MoveCashBasisValues::parse(recs, &move_rec, move_values.clone()).await?;
                tax_cash_basis_values_per_move.insert(move_id, entry);
            }
            let entry = tax_cash_basis_values_per_move
                .get_mut(move_id)
                .expect("the entry was stored above");
            // Python: `move_values.setdefault('partials', []);
            //          move_values['partials'].append(partial_vals)`
            entry.partials.push(PartialCashBasisValues {
                partial: partial.clone(),
                percentage,
                payment_rate,
                // Python: `both_move_posted = partial.debit_move_id.move_id.state == 'posted'
                //          and partial.credit_move_id.move_id.state == 'posted'`
                both_move_posted: debit_move_line.recs("move_id").await?.get("state").await? == v!("posted")
                    && credit_move_line.recs("move_id").await?.get("state").await? == v!("posted"),
                payment_date: payment_date.clone(),
                counterpart_move,
            });
        }
    }

    // Clean-up moves having nothing to process.
    // Python: `{k: v for k, v in tax_cash_basis_values_per_move.items() if v}`
    tax_cash_basis_values_per_move
        .retain(|_move_id, entry| !entry.values.is_empty() || !entry.partials.is_empty());
    Ok(tax_cash_basis_values_per_move)
}

/// `move_values['currency']` browsed back (the currency travels as ids).
fn entry_currency(recs: &Records, move_values: &Object) -> OdooResult<Records> {
    let ids = move_values
        .get("currency")
        .and_then(Value::to_ids)
        .ok_or_else(|| OdooError::internal("move_values['currency'] is missing"))?;
    Ok(recs.model("res.currency").browse(ids))
}

// ---------------------------------------------------------------------------
// The preparation of the cash-basis journal item values
// (account_partial_reconcile.py:377-481).
// ---------------------------------------------------------------------------

/// The body of `_prepare_cash_basis_base_line_vals` (account_partial_reconcile.py:378).
pub(crate) async fn prepare_cash_basis_base_line_vals_impl(
    recs: &Records,
    base_line: &Records,
    balance: f64,
    amount_currency: f64,
) -> OdooResult<Object> {
    // Python: `account = base_line.company_id.account_cash_basis_base_account_id or base_line.account_id`
    let company_base_account = base_line.recs("company_id").await?.recs("account_cash_basis_base_account_id").await?;
    let account = if !company_base_account.is_empty() { company_base_account } else { base_line.recs("account_id").await? };
    // Python: `tax_ids = base_line.tax_ids.flatten_taxes_hierarchy()
    //     .filtered(lambda x: x.tax_exigibility == 'on_payment')`
    let flattened = into_recs(
        base_line.recs("tax_ids").await?.call("flatten_taxes_hierarchy", &[], &Object::new()).await?,
        &recs.model("account.tax"),
    )?;
    let tax_ids = flattened
        .filtered(|x| Box::pin(async move { Ok(x.get("tax_exigibility").await? == v!("on_payment")) }))
        .await?;
    // Python: `is_refund = base_line.is_refund`
    let is_refund = base_line.get("is_refund").await?;
    // Python: `tax_tags = tax_ids.get_tax_tags(is_refund, 'base')`
    let tax_tags = into_recs(
        tax_ids.call("get_tax_tags", &[is_refund, v!("base")], &Object::new()).await?,
        &recs.model("account.account.tag"),
    )?;
    // Python: `product_tags = base_line.tax_tag_ids.filtered(lambda x: x.applicability == 'products')`
    let product_tags = base_line
        .recs("tax_tag_ids").await?
        .filtered(|x| Box::pin(async move { Ok(x.get("applicability").await? == v!("products")) }))
        .await?;
    // Python: `all_tags = tax_tags + product_tags`
    let all_tags = tax_tags.concat_one(&product_tags)?;

    Ok(vals! {
        "name": base_line.recs("move_id").await?.get("name").await?,
        "debit": if balance > 0.0 { v!(balance) } else { v!(0.0) },
        "credit": if balance < 0.0 { v!(-balance) } else { v!(0.0) },
        "amount_currency": v!(amount_currency),
        "currency_id": m2o_id_value(&base_line.recs("currency_id").await?),
        "partner_id": m2o_id_value(&base_line.recs("partner_id").await?),
        "account_id": m2o_id_value(&account),
        "tax_ids": v!([command_triple(odoo::value::Command::Set, 0, Value::from_vec(ids_list_value_of(&tax_ids)))]),
        "tax_tag_ids": v!([command_triple(odoo::value::Command::Set, 0, Value::from_vec(ids_list_value_of(&all_tags)))]),
        "analytic_distribution": base_line.get("analytic_distribution").await?,
        "display_type": base_line.get("display_type").await?,
    })
}

odoo_orm::method! {
    /// `_prepare_cash_basis_base_line_vals(self, base_line, balance, amount_currency)`
    /// (account_partial_reconcile.py:377, `@api.model`): prepare the values to
    /// be used to create the cash basis journal items for the tax base line
    /// passed as parameter.
    ///
    /// :param base_line: An account.move.line being the base of some taxes.
    /// :param balance: The balance to consider for this line.
    /// :param amount_currency: The balance in foreign currency to consider for this line.
    /// :return: A python dictionary that could be passed to the create method
    ///          of account.move.line.
    pub async fn _prepare_cash_basis_base_line_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let base_line: Value = p.get("base_line", Value::Null)?;
        let balance: f64 = p.get("balance", 0.0)?;
        let amount_currency: f64 = p.get("amount_currency", 0.0)?;
        p.done()?;
        let base_line = recs.model("account.move.line").browse(ids_of_value(&base_line));
        Ok(Ret::Value(Value::Object(
            prepare_cash_basis_base_line_vals_impl(recs, &base_line, balance, amount_currency).await?,
        )))
    }
}

/// The body of `_prepare_cash_basis_counterpart_base_line_vals`
/// (account_partial_reconcile.py:410): prepare the move line used as a
/// counterpart of the line created by `_prepare_cash_basis_base_line_vals`.
pub(crate) fn prepare_cash_basis_counterpart_base_line_vals_impl(cb_base_line_vals: &Object) -> OdooResult<Object> {
    let amount_currency = -val_f64(
        cb_base_line_vals
            .get("amount_currency")
            .ok_or_else(|| OdooError::internal("cb_base_line_vals['amount_currency'] is missing"))?,
        "cb_base_line_vals['amount_currency']",
    )?;
    Ok(vals! {
        "name": cb_base_line_vals.req("name")?.clone(),
        "debit": cb_base_line_vals.req("credit")?.clone(),
        "credit": cb_base_line_vals.req("debit")?.clone(),
        "account_id": cb_base_line_vals.req("account_id")?.clone(),
        "amount_currency": v!(amount_currency),
        "currency_id": cb_base_line_vals.req("currency_id")?.clone(),
        "partner_id": cb_base_line_vals.req("partner_id")?.clone(),
        "analytic_distribution": cb_base_line_vals.req("analytic_distribution")?.clone(),
        "display_type": cb_base_line_vals.req("display_type")?.clone(),
    })
}

odoo_orm::method! {
    /// `_prepare_cash_basis_counterpart_base_line_vals(self, cb_base_line_vals)`
    /// (account_partial_reconcile.py:409, `@api.model`): prepare the move line
    /// used as a counterpart of the line created by
    /// `_prepare_cash_basis_base_line_vals`.
    pub async fn _prepare_cash_basis_counterpart_base_line_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let cb_base_line_vals: Object = p.get("cb_base_line_vals", Object::new())?;
        p.done()?;
        Ok(Ret::Value(Value::Object(prepare_cash_basis_counterpart_base_line_vals_impl(&cb_base_line_vals)?)))
    }
}

/// The body of `_prepare_cash_basis_tax_line_vals` (account_partial_reconcile.py:431).
pub(crate) async fn prepare_cash_basis_tax_line_vals_impl(
    recs: &Records,
    tax_line: &Records,
    balance: f64,
    amount_currency: f64,
) -> OdooResult<Object> {
    // Python: `tax_ids = tax_line.tax_ids.filtered(lambda x: x.tax_exigibility == 'on_payment')`
    let tax_ids = tax_line
        .recs("tax_ids").await?
        .filtered(|x| Box::pin(async move { Ok(x.get("tax_exigibility").await? == v!("on_payment")) }))
        .await?;
    let repartition_lines = tax_line.recs("tax_repartition_line_id").await?;
    // Python: `base_tags = tax_ids.get_tax_tags(
    //     tax_line.tax_repartition_line_id.filtered(lambda rl: rl.document_type == 'refund').tax_id, 'base')`
    let refund_taxes = repartition_lines
        .filtered(|rl| Box::pin(async move { Ok(rl.get("document_type").await? == v!("refund")) }))
        .await?
        .mapped_recs("tax_id").await?;
    let base_tags = into_recs(
        tax_ids.call("get_tax_tags", &[rec_ids_value_of(&refund_taxes)?, v!("base")], &Object::new()).await?,
        &recs.model("account.account.tag"),
    )?;
    // Python: `product_tags = tax_line.tax_tag_ids.filtered(lambda x: x.applicability == 'products')`
    let product_tags = tax_line
        .recs("tax_tag_ids").await?
        .filtered(|x| Box::pin(async move { Ok(x.get("applicability").await? == v!("products")) }))
        .await?;
    // Python: `all_tags = base_tags + tax_line.tax_repartition_line_id.tag_ids + product_tags`
    let all_tags = base_tags
        .concat_one(&repartition_lines.mapped_recs("tag_ids").await?)?
        .concat_one(&product_tags)?;

    // Python: `'account_id': tax_line.tax_repartition_line_id.account_id.id
    //          or tax_line.company_id.account_cash_basis_base_account_id.id or tax_line.account_id.id`
    let repartition_account = repartition_lines.recs("account_id").await?;
    let company_base_account = tax_line.recs("company_id").await?.recs("account_cash_basis_base_account_id").await?;
    let line_account = tax_line.recs("account_id").await?;
    let account = if !repartition_account.is_empty() {
        repartition_account
    } else if !company_base_account.is_empty() {
        company_base_account
    } else {
        line_account
    };

    Ok(vals! {
        "name": tax_line.get("name").await?,
        "debit": if balance > 0.0 { v!(balance) } else { v!(0.0) },
        "credit": if balance < 0.0 { v!(-balance) } else { v!(0.0) },
        "tax_base_amount": tax_line.get("tax_base_amount").await?,
        "tax_repartition_line_id": m2o_id_value(&repartition_lines),
        "tax_ids": v!([command_triple(odoo::value::Command::Set, 0, Value::from_vec(ids_list_value_of(&tax_ids)))]),
        "tax_tag_ids": v!([command_triple(odoo::value::Command::Set, 0, Value::from_vec(ids_list_value_of(&all_tags)))]),
        "account_id": m2o_id_value(&account),
        "amount_currency": v!(amount_currency),
        "currency_id": m2o_id_value(&tax_line.recs("currency_id").await?),
        "partner_id": m2o_id_value(&tax_line.recs("partner_id").await?),
        "analytic_distribution": tax_line.get("analytic_distribution").await?,
        "display_type": tax_line.get("display_type").await?,
    })
}

odoo_orm::method! {
    /// `_prepare_cash_basis_tax_line_vals(self, tax_line, balance, amount_currency)`
    /// (account_partial_reconcile.py:430, `@api.model`): prepare the move line
    /// corresponding to a tax in the cash basis entry.
    pub async fn _prepare_cash_basis_tax_line_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let tax_line: Value = p.get("tax_line", Value::Null)?;
        let balance: f64 = p.get("balance", 0.0)?;
        let amount_currency: f64 = p.get("amount_currency", 0.0)?;
        p.done()?;
        let tax_line = recs.model("account.move.line").browse(ids_of_value(&tax_line));
        Ok(Ret::Value(Value::Object(
            prepare_cash_basis_tax_line_vals_impl(recs, &tax_line, balance, amount_currency).await?,
        )))
    }
}

/// The body of `_prepare_cash_basis_counterpart_tax_line_vals`
/// (account_partial_reconcile.py:462): prepare the move line used as a
/// counterpart of the line created by `_prepare_cash_basis_tax_line_vals`.
pub(crate) async fn prepare_cash_basis_counterpart_tax_line_vals_impl(
    tax_line: &Records,
    cb_tax_line_vals: &Object,
) -> OdooResult<Object> {
    let amount_currency = -val_f64(
        cb_tax_line_vals
            .get("amount_currency")
            .ok_or_else(|| OdooError::internal("cb_tax_line_vals['amount_currency'] is missing"))?,
        "cb_tax_line_vals['amount_currency']",
    )?;
    Ok(vals! {
        "name": cb_tax_line_vals.req("name")?.clone(),
        "debit": cb_tax_line_vals.req("credit")?.clone(),
        "credit": cb_tax_line_vals.req("debit")?.clone(),
        "account_id": m2o_id_value(&tax_line.recs("account_id").await?),
        "amount_currency": v!(amount_currency),
        "currency_id": cb_tax_line_vals.req("currency_id")?.clone(),
        "partner_id": cb_tax_line_vals.req("partner_id")?.clone(),
        "analytic_distribution": cb_tax_line_vals.req("analytic_distribution")?.clone(),
        "display_type": cb_tax_line_vals.req("display_type")?.clone(),
    })
}

odoo_orm::method! {
    /// `_prepare_cash_basis_counterpart_tax_line_vals(self, tax_line, cb_tax_line_vals)`
    /// (account_partial_reconcile.py:461, `@api.model`): prepare the move line
    /// used as a counterpart of the line created by
    /// `_prepare_cash_basis_tax_line_vals`.
    pub async fn _prepare_cash_basis_counterpart_tax_line_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let tax_line: Value = p.get("tax_line", Value::Null)?;
        let cb_tax_line_vals: Object = p.get("cb_tax_line_vals", Object::new())?;
        p.done()?;
        let tax_line = recs.model("account.move.line").browse(ids_of_value(&tax_line));
        Ok(Ret::Value(Value::Object(
            prepare_cash_basis_counterpart_tax_line_vals_impl(&tax_line, &cb_tax_line_vals).await?,
        )))
    }
}

// ---------------------------------------------------------------------------
// The grouping keys (account_partial_reconcile.py:483-545).
// ---------------------------------------------------------------------------

/// `frozendict(base_line_vals['analytic_distribution'] or {})`: the
/// distribution value, or an empty dict when falsy.
fn frozendict_of(value: Option<&Value>) -> OdooResult<Value> {
    match value {
        Some(value) if value.is_truthy() => match value {
            Value::Object(object) => Ok(Value::Object(object.clone())),
            other => Err(OdooError::internal(format!(
                "analytic_distribution must be a dict, got {}",
                other.type_name(),
            ))),
        },
        _ => Ok(Value::Object(Object::new())),
    }
}

/// The body of `_get_cash_basis_base_line_grouping_key_from_vals`
/// (account_partial_reconcile.py:484): get the grouping key of a cash basis
/// base line that hasn't yet been created.
pub(crate) async fn get_cash_basis_base_line_grouping_key_from_vals_impl(
    recs: &Records,
    base_line_vals: &Object,
) -> OdooResult<Value> {
    // Python: `tax_ids = base_line_vals['tax_ids'][0][2]` -- decode [(6, 0, [...])]
    let command = base_line_vals
        .get("tax_ids")
        .and_then(|v| v.idx(0))
        .ok_or_else(|| OdooError::internal("base_line_vals['tax_ids'][0] is missing"))?;
    let tax_ids = command
        .idx(2)
        .and_then(Value::to_ids)
        .ok_or_else(|| OdooError::internal("base_line_vals['tax_ids'][0][2] is missing"))?;
    // Python: `base_taxes = self.env['account.tax'].browse(tax_ids)`
    let base_taxes = recs.model("account.tax").browse(tax_ids);
    let on_payment = base_taxes
        .filtered(|x| Box::pin(async move { Ok(x.get("tax_exigibility").await? == v!("on_payment")) }))
        .await?;
    Ok(Value::Tuple(vec![
        base_line_vals.req("currency_id")?.clone(),
        base_line_vals.req("partner_id")?.clone(),
        base_line_vals.req("account_id")?.clone(),
        Value::from_vec(ids_list_value_of(&on_payment)),
        frozendict_of(base_line_vals.get("analytic_distribution"))?,
    ]))
}

odoo_orm::method! {
    /// `_get_cash_basis_base_line_grouping_key_from_vals(self, base_line_vals)`
    /// (account_partial_reconcile.py:483, `@api.model`).
    pub async fn _get_cash_basis_base_line_grouping_key_from_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let base_line_vals: Object = p.get("base_line_vals", Object::new())?;
        p.done()?;
        Ok(Ret::Value(get_cash_basis_base_line_grouping_key_from_vals_impl(recs, &base_line_vals).await?))
    }
}

/// The body of `_get_cash_basis_base_line_grouping_key_from_record`
/// (account_partial_reconcile.py:500): get the grouping key of a journal item
/// being a base line.
pub(crate) async fn get_cash_basis_base_line_grouping_key_from_record_impl(
    recs: &Records,
    base_line: &Records,
    account: Option<&Records>,
) -> OdooResult<Value> {
    // Python: `(account or base_line.account_id)`
    let line_account = base_line.recs("account_id").await?;
    let account = match account {
        Some(account) if !account.is_empty() => account.clone(),
        _ => line_account,
    };
    // Python: `tuple(base_line.tax_ids.flatten_taxes_hierarchy()
    //     .filtered(lambda x: x.tax_exigibility == 'on_payment').ids)`
    let flattened = into_recs(
        base_line.recs("tax_ids").await?.call("flatten_taxes_hierarchy", &[], &Object::new()).await?,
        &recs.model("account.tax"),
    )?;
    let on_payment = flattened
        .filtered(|x| Box::pin(async move { Ok(x.get("tax_exigibility").await? == v!("on_payment")) }))
        .await?;
    let distribution = base_line.get("analytic_distribution").await?;
    Ok(Value::Tuple(vec![
        m2o_id_value(&base_line.recs("currency_id").await?),
        m2o_id_value(&base_line.recs("partner_id").await?),
        m2o_id_value(&account),
        Value::from_vec(ids_list_value_of(&on_payment)),
        frozendict_of(Some(&distribution))?,
    ]))
}

odoo_orm::method! {
    /// `_get_cash_basis_base_line_grouping_key_from_record(self, base_line, account=None)`
    /// (account_partial_reconcile.py:499, `@api.model`): get the grouping key
    /// of a journal item being a base line.
    pub async fn _get_cash_basis_base_line_grouping_key_from_record(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let base_line: Value = p.get("base_line", Value::Null)?;
        let account: Option<Value> = p.opt("account")?;
        p.done()?;
        let base_line = recs.model("account.move.line").browse(ids_of_value(&base_line));
        let account = account.map(|ids| recs.model("account.account").browse(ids_of_value(&ids)));
        Ok(Ret::Value(
            get_cash_basis_base_line_grouping_key_from_record_impl(recs, &base_line, account.as_ref()).await?,
        ))
    }
}

/// The body of `_get_cash_basis_tax_line_grouping_key_from_vals`
/// (account_partial_reconcile.py:515): get the grouping key of a cash basis
/// tax line that hasn't yet been created.
pub(crate) async fn get_cash_basis_tax_line_grouping_key_from_vals_impl(
    recs: &Records,
    tax_line_vals: &Object,
) -> OdooResult<Value> {
    // Python: `tax_ids = tax_line_vals['tax_ids'][0][2]` -- decode [(6, 0, [...])]
    let command = tax_line_vals
        .get("tax_ids")
        .and_then(|v| v.idx(0))
        .ok_or_else(|| OdooError::internal("tax_line_vals['tax_ids'][0] is missing"))?;
    let tax_ids = command
        .idx(2)
        .and_then(Value::to_ids)
        .ok_or_else(|| OdooError::internal("tax_line_vals['tax_ids'][0][2] is missing"))?;
    // Python: `base_taxes = self.env['account.tax'].browse(tax_ids)`
    let base_taxes = recs.model("account.tax").browse(tax_ids);
    let on_payment = base_taxes
        .filtered(|x| Box::pin(async move { Ok(x.get("tax_exigibility").await? == v!("on_payment")) }))
        .await?;
    Ok(Value::Tuple(vec![
        tax_line_vals.req("currency_id")?.clone(),
        tax_line_vals.req("partner_id")?.clone(),
        tax_line_vals.req("account_id")?.clone(),
        Value::from_vec(ids_list_value_of(&on_payment)),
        tax_line_vals.req("tax_repartition_line_id")?.clone(),
        frozendict_of(tax_line_vals.get("analytic_distribution"))?,
    ]))
}

odoo_orm::method! {
    /// `_get_cash_basis_tax_line_grouping_key_from_vals(self, tax_line_vals)`
    /// (account_partial_reconcile.py:514, `@api.model`).
    pub async fn _get_cash_basis_tax_line_grouping_key_from_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let tax_line_vals: Object = p.get("tax_line_vals", Object::new())?;
        p.done()?;
        Ok(Ret::Value(get_cash_basis_tax_line_grouping_key_from_vals_impl(recs, &tax_line_vals).await?))
    }
}

/// The body of `_get_cash_basis_tax_line_grouping_key_from_record`
/// (account_partial_reconcile.py:532): get the grouping key of a journal item
/// being a tax line.
pub(crate) async fn get_cash_basis_tax_line_grouping_key_from_record_impl(
    _recs: &Records,
    tax_line: &Records,
    account: Option<&Records>,
) -> OdooResult<Value> {
    // Python: `(account or tax_line.account_id)`
    let line_account = tax_line.recs("account_id").await?;
    let account = match account {
        Some(account) if !account.is_empty() => account.clone(),
        _ => line_account,
    };
    // Python: `tuple(tax_line.tax_ids.filtered(lambda x: x.tax_exigibility == 'on_payment').ids)`
    let on_payment = tax_line
        .recs("tax_ids").await?
        .filtered(|x| Box::pin(async move { Ok(x.get("tax_exigibility").await? == v!("on_payment")) }))
        .await?;
    let distribution = tax_line.get("analytic_distribution").await?;
    Ok(Value::Tuple(vec![
        m2o_id_value(&tax_line.recs("currency_id").await?),
        m2o_id_value(&tax_line.recs("partner_id").await?),
        m2o_id_value(&account),
        Value::from_vec(ids_list_value_of(&on_payment)),
        m2o_id_value(&tax_line.recs("tax_repartition_line_id").await?),
        frozendict_of(Some(&distribution))?,
    ]))
}

odoo_orm::method! {
    /// `_get_cash_basis_tax_line_grouping_key_from_record(self, tax_line, account=None)`
    /// (account_partial_reconcile.py:531, `@api.model`): get the grouping key
    /// of a journal item being a tax line.
    pub async fn _get_cash_basis_tax_line_grouping_key_from_record(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let tax_line: Value = p.get("tax_line", Value::Null)?;
        let account: Option<Value> = p.opt("account")?;
        p.done()?;
        let tax_line = recs.model("account.move.line").browse(ids_of_value(&tax_line));
        let account = account.map(|ids| recs.model("account.account").browse(ids_of_value(&ids)));
        Ok(Ret::Value(
            get_cash_basis_tax_line_grouping_key_from_record_impl(recs, &tax_line, account.as_ref()).await?,
        ))
    }
}

// ---------------------------------------------------------------------------
// `_create_tax_cash_basis_moves` (account_partial_reconcile.py:547-728).
// ---------------------------------------------------------------------------


// ---------------------------------------------------------------------------
// `_get_draft_caba_move_vals` / `_set_draft_caba_move_vals`
// (account_partial_reconcile.py:730-747).
// ---------------------------------------------------------------------------

/// `move._collect_tax_cash_basis_values() or {}` (account_partial_reconcile.py:732).
async fn collect_move_values_or_empty(move_rec: &Records) -> OdooResult<Object> {
    match move_rec.call("_collect_tax_cash_basis_values", &[], &Object::new()).await? {
        Ret::Value(Value::Object(values)) => Ok(values),
        _ => Ok(Object::new()),
    }
}

/// `[(aml_type, aml.id) for aml_type, aml in values.get('to_process_lines', [])]`
fn caba_lines_value(values: &Object) -> OdooResult<Value> {
    let mut lines = Vec::new();
    if let Some(pairs) = values.get("to_process_lines").and_then(Value::as_slice) {
        for pair in pairs {
            let aml_type = pair.idx(0).cloned().unwrap_or(Value::Null);
            let aml_id = pair.idx(1).cloned().unwrap_or(Value::Null);
            lines.push(Value::Tuple(vec![aml_type, aml_id]));
        }
    }
    Ok(Value::from_vec(lines))
}

odoo_orm::method! {
    /// `_get_draft_caba_move_vals(self)` (account_partial_reconcile.py:730):
    /// the JSON snapshot of the cash-basis data of the two moves, stored on
    /// `draft_caba_move_vals` while the entry is still a draft.
    pub async fn _get_draft_caba_move_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // Python: `debit_vals = self.debit_move_id.move_id._collect_tax_cash_basis_values() or {}`
        let debit_vals = collect_move_values_or_empty(&recs.recs("debit_move_id").await?.recs("move_id").await?).await?;
        // Python: `credit_vals = self.credit_move_id.move_id._collect_tax_cash_basis_values() or {}`
        let credit_vals = collect_move_values_or_empty(&recs.recs("credit_move_id").await?.recs("move_id").await?).await?;
        // Python: `if not debit_vals and not credit_vals: return False`
        if debit_vals.is_empty() && credit_vals.is_empty() {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        let mut payload = Object::new();
        payload.insert("debit_caba_lines".to_string(), caba_lines_value(&debit_vals)?);
        payload.insert(
            "debit_total_balance".to_string(),
            debit_vals.get("total_balance").cloned().unwrap_or(Value::Null),
        );
        payload.insert(
            "debit_total_amount_currency".to_string(),
            debit_vals.get("total_amount_currency").cloned().unwrap_or(Value::Null),
        );
        payload.insert("credit_caba_lines".to_string(), caba_lines_value(&credit_vals)?);
        payload.insert(
            "credit_total_balance".to_string(),
            credit_vals.get("total_balance").cloned().unwrap_or(Value::Null),
        );
        payload.insert(
            "credit_total_amount_currency".to_string(),
            credit_vals.get("total_amount_currency").cloned().unwrap_or(Value::Null),
        );
        // Python: `return json.dumps({...})` -- the port's `serde_json` writes
        // the JSON without the spaces `json.dumps` puts after the separators
        // (see the status file, Deviations).
        let json = serde_json::to_string(&Value::Object(payload).to_json())
            .map_err(|e| OdooError::internal(format!("cannot dump the draft caba move values: {e}")))?;
        Ok(Ret::Value(Value::from(json)))
    }
}

odoo_orm::method! {
    /// `_set_draft_caba_move_vals(self)` (account_partial_reconcile.py:745).
    pub async fn _set_draft_caba_move_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for partial in recs.iter() {
            // Python: `partial.draft_caba_move_vals = partial._get_draft_caba_move_vals()`
            let vals = ret_value(
                partial.call("_get_draft_caba_move_vals", &[], &Object::new()).await?,
                "_get_draft_caba_move_vals",
            )?;
            partial.set("draft_caba_move_vals", vals).await?;
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;

    use odoo::sql_db::Cursor;
    use odoo_orm::addon::ModelDef;
    use odoo_orm::environments::Environment;
    use odoo_orm::fields::{FieldDef, SelectionSpec};
    use odoo_orm::identifiers::Id;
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

    odoo_orm::method! {
        /// The test stub of `account.tax.flatten_taxes_hierarchy` (unit
        /// account-mdl-account_tax_2): returns the taxes themselves.
        async fn flatten_taxes_hierarchy_stub(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Params::new(args, kwargs).done()?;
            Ok(Ret::Records(recs.clone()))
        }
    }

    odoo_orm::method! {
        /// The test stub of `account.tax.get_tax_tags` (unit
        /// account-mdl-account_tax_4): no tag comes back.
        async fn get_tax_tags_stub(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let mut p = Params::new(args, kwargs);
            let _ignored = p.remaining(); // (is_refund, repartition_type)
            p.done()?;
            Ok(Ret::Records(recs.model("account.account.tag")))
        }
    }

    odoo_orm::method! {
        /// The test stub of `account.move._collect_tax_cash_basis_values`
        /// (unit account-mdl-account_move_5): a fixed dict standing for the
        /// per-move collection, keyed from the move's cached name so the two
        /// fixture moves differ.
        async fn collect_tax_cash_basis_values_stub(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Params::new(args, kwargs).done()?;
            // the real method starts with `self.ensure_one()`
            recs.ensure_one()?;
            Ok(Ret::Value(v!({
                "move": rec_ids_value_of(recs).unwrap_or(Value::Bool(false)),
                "to_process_lines": Value::from_vec(vec![Value::from_vec(vec![v!("tax"), v!(21)])]),
                "total_balance": 100.0,
                "total_amount_currency": 110.0,
                "is_fully_paid": false,
            })))
        }
    }

    /// A registry with the partial model and the stubs the cash-basis methods
    /// touch, on a null-cursor superuser environment.
    fn test_env(context: Object) -> Environment {
        let mut registry = Registry::init("test_db", Vec::new());
        registry.set_model("account.partial.reconcile", Arc::new(partial_class()));
        let aml_fields = vec![
            FieldDef::boolean("is_refund"),
            FieldDef::char("name"),
            FieldDef::json("analytic_distribution"),
            FieldDef::char("display_type"),
            FieldDef::monetary("amount_residual_currency", "currency_id"),
            FieldDef::many2one("account_id", "account.account"),
            FieldDef::many2one("company_id", "res.company"),
            FieldDef::many2one("currency_id", "res.currency"),
            FieldDef::many2one("move_id", "account.move"),
            FieldDef::many2one("partner_id", "res.partner"),
            FieldDef::many2one("tax_repartition_line_id", "account.tax.repartition.line"),
            FieldDef::many2many("tax_ids", "account.tax", "account_move_line_account_tax_rel", "account_move_line_id", "account_tax_id"),
            FieldDef::many2many("tax_tag_ids", "account.account.tag", "account_move_line_account_tag_rel", "account_move_line_id", "account_tag_id"),
        ];
        registry.set_model(
            "account.move.line",
            Arc::new(install(stub_class("account.move.line", aml_fields), Vec::new())),
        );
        registry.set_model(
            "account.move",
            Arc::new(install(
                stub_class("account.move", vec![FieldDef::char("name")]),
                vec![Method::new("_collect_tax_cash_basis_values", collect_tax_cash_basis_values_stub)],
            )),
        );
        registry.set_model(
            "account.tax",
            Arc::new(install(
                stub_class("account.tax", vec![FieldDef::selection("tax_exigibility", SelectionSpec::Static(vec![
                    ("on_invoice".into(), "Payment on invoice".into()),
                    ("on_payment".into(), "Payment on payment".into()),
                ]))]),
                vec![
                    Method::new("flatten_taxes_hierarchy", flatten_taxes_hierarchy_stub),
                    Method::new("get_tax_tags", get_tax_tags_stub),
                ],
            )),
        );
        registry.set_model(
            "account.account.tag",
            Arc::new(stub_class("account.account.tag", vec![FieldDef::selection("applicability", SelectionSpec::Static(vec![
                ("taxes".into(), "Taxes".into()),
                ("products".into(), "Products".into()),
            ]))])),
        );
        registry.set_model(
            "res.company",
            Arc::new(stub_class(
                "res.company",
                vec![FieldDef::many2one("account_cash_basis_base_account_id", "account.account")],
            )),
        );
        registry.set_model("res.currency", Arc::new(stub_class("res.currency", vec![FieldDef::char("name")])));
        registry.set_model("res.partner", Arc::new(stub_class("res.partner", vec![FieldDef::char("name")])));
        registry.set_model("res.users", Arc::new(stub_class("res.users", vec![FieldDef::char("name")])));
        registry.set_model("account.account", Arc::new(stub_class("account.account", vec![FieldDef::char("name")])));
        // the relation tables of the many2many fields of the move lines (their
        // models must exist for the field setup)
        registry.set_model(
            "account_move_line_account_tax_rel",
            Arc::new(stub_class("account_move_line_account_tax_rel", vec![])),
        );
        registry.set_model(
            "account_move_line_account_tag_rel",
            Arc::new(stub_class("account_move_line_account_tag_rel", vec![])),
        );
        registry.set_model(
            "account.tax.repartition.line",
            Arc::new(stub_class(
                "account.tax.repartition.line",
                vec![
                    FieldDef::selection("document_type", SelectionSpec::Static(vec![
                        ("invoice".into(), "Invoice".into()),
                        ("refund".into(), "Refund".into()),
                    ])),
                    FieldDef::many2one("account_id", "account.account"),
                    FieldDef::many2many("tag_ids", "account_tax_rep_tags_rel", "rep_line_id", "tag_id", "account.account.tag"),
                ],
            )),
        );
        Environment::new(Cursor::null("test_db"), odoo::init::SUPERUSER_ID, context, true, Arc::new(registry))
            .expect("environment")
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
        // the log-access columns the write path maintains
        for (name, field) in [
            ("create_uid", FieldDef::many2one("create_uid", "res.users")),
            ("create_date", FieldDef::datetime("create_date")),
            ("write_uid", FieldDef::many2one("write_uid", "res.users")),
            ("write_date", FieldDef::datetime("write_date")),
        ] {
            class.fields.insert(name.to_string(), defined("account.partial.reconcile", field));
        }
        install(class, super::super::AccountPartialReconcile.methods())
    }

    /// The counterpart of a cash-basis base line swaps debit and credit and
    /// negates the foreign-currency amount (account_partial_reconcile.py:410).
    #[test]
    fn test_prepare_cash_basis_counterpart_base_line_vals() {
        let cb_line_vals = vals! {
            "name": "INV/2024/0001",
            "debit": v!(12.5),
            "credit": v!(0.0),
            "account_id": v!(3),
            "amount_currency": v!(-110.0),
            "currency_id": v!(2),
            "partner_id": Value::Bool(false),
            "analytic_distribution": v!({"dep": 100.0}),
            "display_type": v!("product"),
        };
        let counterpart = prepare_cash_basis_counterpart_base_line_vals_impl(&cb_line_vals).expect("counterpart");
        assert_eq!(counterpart.get("name").and_then(Value::as_str), Some("INV/2024/0001"));
        assert_eq!(counterpart.get("debit").and_then(Value::as_f64), Some(0.0));
        assert_eq!(counterpart.get("credit").and_then(Value::as_f64), Some(12.5));
        assert_eq!(counterpart.get("amount_currency").and_then(Value::as_f64), Some(110.0));
        // the untouched keys are copied as they are
        assert_eq!(counterpart.get("account_id").and_then(Value::as_i64), Some(3));
        assert_eq!(counterpart.get("currency_id").and_then(Value::as_i64), Some(2));
        assert_eq!(counterpart.get("partner_id"), Some(&Value::Bool(false)));
        assert_eq!(counterpart.get("analytic_distribution"), cb_line_vals.get("analytic_distribution"));
        assert_eq!(counterpart.get("display_type").and_then(Value::as_str), Some("product"));
    }

    /// The counterpart of a cash-basis tax line swaps the amounts and takes
    /// the account of the tax line itself (account_partial_reconcile.py:462).
    #[tokio::test]
    async fn test_prepare_cash_basis_counterpart_tax_line_vals() {
        let env = test_env(Object::new());
        let tax_line = env.model("account.move.line").browse(vec![Id::Db(10)]);
        tax_line.update_cache(vals! {"account_id": v!(55)}, false).await.expect("seed the cache");
        let cb_tax_line_vals = vals! {
            "name": "TAX",
            "debit": v!(0.0),
            "credit": v!(3.5),
            "amount_currency": v!(-7.0),
            "currency_id": v!(2),
            "partner_id": v!(9),
            "analytic_distribution": v!({}),
            "display_type": v!("tax"),
        };
        let counterpart =
            prepare_cash_basis_counterpart_tax_line_vals_impl(&tax_line, &cb_tax_line_vals).await.expect("counterpart");
        assert_eq!(counterpart.get("debit").and_then(Value::as_f64), Some(3.5));
        assert_eq!(counterpart.get("credit").and_then(Value::as_f64), Some(0.0));
        assert_eq!(counterpart.get("amount_currency").and_then(Value::as_f64), Some(7.0));
        // Python: `'account_id': tax_line.account_id.id`
        assert_eq!(counterpart.get("account_id").and_then(Value::as_i64), Some(55));
    }

    /// The base-line grouping key from vals decodes the `(6, 0, ids)` command
    /// and keeps only the payment-exigible taxes
    /// (account_partial_reconcile.py:484).
    #[tokio::test]
    async fn test_get_cash_basis_base_line_grouping_key_from_vals() {
        let env = test_env(Object::new());
        let recs = env.model("account.partial.reconcile");
        // tax 7 is on_payment, tax 8 is on_invoice
        let tax7 = env.model("account.tax").browse(vec![Id::Db(7)]);
        tax7.update_cache(vals! {"tax_exigibility": v!("on_payment")}, false).await.expect("seed the cache");
        let tax8 = env.model("account.tax").browse(vec![Id::Db(8)]);
        tax8.update_cache(vals! {"tax_exigibility": v!("on_invoice")}, false).await.expect("seed the cache");

        let base_line_vals = vals! {
            "currency_id": v!(2),
            "partner_id": Value::Bool(false),
            "account_id": v!(3),
            "tax_ids": Value::from_vec(vec![command_triple(
                odoo::value::Command::Set,
                0,
                Value::from_vec(vec![v!(8), v!(7)]),
            )]),
            "analytic_distribution": v!({"dep": 100.0}),
        };
        let ret = recs
            .call(
                "_get_cash_basis_base_line_grouping_key_from_vals",
                &[Value::Object(base_line_vals.clone())],
                &Object::new(),
            )
            .await
            .expect("grouping key");
        let Ret::Value(Value::Tuple(key)) = ret else {
            panic!("expected a tuple");
        };
        assert_eq!(key.len(), 5);
        assert_eq!(key[0], v!(2));
        assert_eq!(key[1], Value::Bool(false));
        assert_eq!(key[2], v!(3));
        assert_eq!(key[3], v!([7]), "only the on_payment taxes, in recordset order");
        // Python: `frozendict(analytic_distribution or {})`
        assert_eq!(key[4], v!({"dep": 100.0}));
    }

    /// The base-line grouping key from a record takes the shadowing account
    /// when given, and flattens the tax hierarchy first
    /// (account_partial_reconcile.py:500).
    #[tokio::test]
    async fn test_get_cash_basis_base_line_grouping_key_from_record() {
        let env = test_env(Object::new());
        let recs = env.model("account.partial.reconcile");
        let tax7 = env.model("account.tax").browse(vec![Id::Db(7)]);
        tax7.update_cache(vals! {"tax_exigibility": v!("on_payment")}, false).await.expect("seed the cache");
        let base_line = env.model("account.move.line").browse(vec![Id::Db(10)]);
        base_line
            .update_cache(
                vals! {
                    "currency_id": v!(2),
                    "partner_id": v!(9),
                    "account_id": v!(3),
                    "tax_ids": v!([7]),
                    "analytic_distribution": Value::Bool(false),
                },
                false,
            )
            .await
            .expect("seed the cache");
        let shadow = env.model("account.account").browse(vec![Id::Db(33)]);

        let ret = recs
            .call(
                "_get_cash_basis_base_line_grouping_key_from_record",
                &[rec_ids_value_of(&base_line).expect("ids"), rec_ids_value_of(&shadow).expect("ids")],
                &Object::new(),
            )
            .await
            .expect("grouping key");
        let Ret::Value(Value::Tuple(key)) = ret else {
            panic!("expected a tuple");
        };
        assert_eq!(key[0], v!(2));
        assert_eq!(key[1], v!(9));
        // Python: `(account or base_line.account_id).id` -- the shadowing one
        assert_eq!(key[2], v!(33));
        assert_eq!(key[3], v!([7]));
        // Python: `frozendict(analytic_distribution or {})` -- a falsy value is
        // an empty dict
        assert_eq!(key[4], v!({}));
    }

    /// The tax-line grouping key from vals adds the repartition line in
    /// fifth position (account_partial_reconcile.py:515).
    #[tokio::test]
    async fn test_get_cash_basis_tax_line_grouping_key_from_vals() {
        let env = test_env(Object::new());
        let recs = env.model("account.partial.reconcile");
        let tax7 = env.model("account.tax").browse(vec![Id::Db(7)]);
        tax7.update_cache(vals! {"tax_exigibility": v!("on_payment")}, false).await.expect("seed the cache");

        let tax_line_vals = vals! {
            "currency_id": v!(2),
            "partner_id": Value::Bool(false),
            "account_id": v!(4),
            "tax_ids": Value::from_vec(vec![command_triple(
                odoo::value::Command::Set,
                0,
                Value::from_vec(vec![v!(7)]),
            )]),
            "tax_repartition_line_id": v!(77),
            "analytic_distribution": Value::Bool(false),
        };
        let ret = recs
            .call(
                "_get_cash_basis_tax_line_grouping_key_from_vals",
                &[Value::Object(tax_line_vals.clone())],
                &Object::new(),
            )
            .await
            .expect("grouping key");
        let Ret::Value(Value::Tuple(key)) = ret else {
            panic!("expected a tuple");
        };
        assert_eq!(key.len(), 6);
        assert_eq!(key[0], v!(2));
        assert_eq!(key[1], Value::Bool(false));
        assert_eq!(key[2], v!(4));
        assert_eq!(key[3], v!([7]));
        // Python: `tax_line_vals['tax_repartition_line_id']`, as it is
        assert_eq!(key[4], v!(77));
        assert_eq!(key[5], v!({}));
    }

    /// `_prepare_cash_basis_base_line_vals` assembles the cash-basis journal
    /// item values of a base line (account_partial_reconcile.py:378).
    #[tokio::test]
    async fn test_prepare_cash_basis_base_line_vals() {
        let env = test_env(Object::new());
        let recs = env.model("account.partial.reconcile");
        let tax7 = env.model("account.tax").browse(vec![Id::Db(7)]);
        tax7.update_cache(vals! {"tax_exigibility": v!("on_payment")}, false).await.expect("seed the cache");
        let base_line = env.model("account.move.line").browse(vec![Id::Db(10)]);
        base_line
            .update_cache(
                vals! {
                    "is_refund": false,
                    "move_id": v!(5),
                    "tax_ids": v!([7, 8]),
                    "tax_tag_ids": v!([]),
                    "currency_id": v!(2),
                    "partner_id": v!(9),
                    "account_id": v!(3),
                    "company_id": Value::Bool(false),
                    "analytic_distribution": v!({"dep": 100.0}),
                    "display_type": v!("product"),
                },
                false,
            )
            .await
            .expect("seed the cache");
        let move5 = env.model("account.move").browse(vec![Id::Db(5)]);
        move5.update_cache(vals! {"name": v!("INV/2024/0001")}, false).await.expect("seed the cache");
        let tax8 = env.model("account.tax").browse(vec![Id::Db(8)]);
        tax8.update_cache(vals! {"tax_exigibility": v!("on_invoice")}, false).await.expect("seed the cache");

        let ret = recs
            .call(
                "_prepare_cash_basis_base_line_vals",
                &[rec_ids_value_of(&base_line).expect("ids"), v!(-5.0), v!(-110.0)],
                &Object::new(),
            )
            .await
            .expect("_prepare_cash_basis_base_line_vals");
        let Ret::Value(Value::Object(vals_)) = ret else {
            panic!("expected a vals dict");
        };
        assert_eq!(vals_.get("name").and_then(Value::as_str), Some("INV/2024/0001"));
        // Python: `'debit': balance if balance > 0.0 else 0.0`
        assert_eq!(vals_.get("debit").and_then(Value::as_f64), Some(0.0));
        assert_eq!(vals_.get("credit").and_then(Value::as_f64), Some(5.0));
        assert_eq!(vals_.get("amount_currency").and_then(Value::as_f64), Some(-110.0));
        assert_eq!(vals_.get("currency_id").and_then(Value::as_i64), Some(2));
        assert_eq!(vals_.get("partner_id").and_then(Value::as_i64), Some(9));
        assert_eq!(vals_.get("account_id").and_then(Value::as_i64), Some(3));
        // Python: `tax_ids = base_line.tax_ids.flatten_taxes_hierarchy()
        //     .filtered(lambda x: x.tax_exigibility == 'on_payment')`
        // -- only tax 7 survives, as `[(6, 0, [7])]`
        let tax_ids = vals_.get("tax_ids").and_then(Value::as_slice).expect("tax_ids commands");
        assert_eq!(tax_ids.len(), 1);
        assert_eq!(tax_ids[0], command_triple(odoo::value::Command::Set, 0, v!([7])));
        // `all_tags = tax_tags + product_tags` -- both stubs give none
        let tag_ids = vals_.get("tax_tag_ids").and_then(Value::as_slice).expect("tag commands");
        assert_eq!(tag_ids.len(), 1);
        assert_eq!(tag_ids[0], command_triple(odoo::value::Command::Set, 0, v!([])));
        assert_eq!(vals_.get("analytic_distribution"), Some(&v!({"dep": 100.0})));
        assert_eq!(vals_.get("display_type").and_then(Value::as_str), Some("product"));
    }

    /// `_get_draft_caba_move_vals` dumps the JSON snapshot of the two moves,
    /// or `False` when neither has cash-basis data
    /// (account_partial_reconcile.py:730).
    #[tokio::test]
    async fn test_get_draft_caba_move_vals() {
        let env = test_env(Object::new());
        let partial = env.model("account.partial.reconcile").browse(vec![Id::Db(1)]);
        partial
            .update_cache(vals! {"debit_move_id": v!(1), "credit_move_id": v!(2)}, false)
            .await
            .expect("seed the cache");
        let line1 = env.model("account.move.line").browse(vec![Id::Db(1)]);
        line1.update_cache(vals! {"move_id": v!(5)}, false).await.expect("seed the cache");
        let line2 = env.model("account.move.line").browse(vec![Id::Db(2)]);
        line2.update_cache(vals! {"move_id": v!(6)}, false).await.expect("seed the cache");

        let ret = partial
            .call("_get_draft_caba_move_vals", &[], &Object::new())
            .await
            .expect("_get_draft_caba_move_vals");
        let Ret::Value(json) = ret else {
            panic!("expected the JSON text");
        };
        let parsed: serde_json::Value = serde_json::from_str(json.as_str().expect("a string")).expect("valid json");
        assert_eq!(
            parsed.get("debit_caba_lines"),
            Some(&serde_json::json!([["tax", 21]])),
        );
        assert_eq!(parsed.get("debit_total_balance"), Some(&serde_json::json!(100.0)));
        assert_eq!(parsed.get("debit_total_amount_currency"), Some(&serde_json::json!(110.0)));
        assert_eq!(parsed.get("credit_caba_lines"), Some(&serde_json::json!([["tax", 21]])));
        assert_eq!(parsed.get("credit_total_balance"), Some(&serde_json::json!(100.0)));
        assert_eq!(parsed.get("credit_total_amount_currency"), Some(&serde_json::json!(110.0)));

        // a partial whose lines belong to no move: `_collect_tax_cash_basis_values()`
        // would return `None` on a real move; the stub always returns a dict,
        // so the False branch is exercised on a partial whose moves have no
        // cached id at all (the stub returns the empty-ids form and the port
        // keeps it falsy)
        let empty = env.model("account.partial.reconcile").browse(vec![Id::Db(2)]);
        empty
            .update_cache(vals! {"debit_move_id": Value::Bool(false), "credit_move_id": Value::Bool(false)}, false)
            .await
            .expect("seed the cache");
        let ret = empty
            .call("_get_draft_caba_move_vals", &[], &Object::new())
            .await;
        // an empty debit_move_id gives an empty move recordset; Python would
        // raise ensure_one inside account.move's method -- the port errors the
        // same way
        assert!(ret.is_err());
    }

    /// `_set_draft_caba_move_vals` stores the JSON snapshot on
    /// `draft_caba_move_vals` (account_partial_reconcile.py:745).
    #[tokio::test]
    async fn test_set_draft_caba_move_vals() {
        let env = test_env(Object::new());
        let partial = env.model("account.partial.reconcile").browse(vec![Id::Db(1)]);
        partial
            .update_cache(vals! {"debit_move_id": v!(1), "credit_move_id": v!(2)}, false)
            .await
            .expect("seed the cache");
        let line1 = env.model("account.move.line").browse(vec![Id::Db(1)]);
        line1.update_cache(vals! {"move_id": v!(5)}, false).await.expect("seed the cache");
        let line2 = env.model("account.move.line").browse(vec![Id::Db(2)]);
        line2.update_cache(vals! {"move_id": v!(6)}, false).await.expect("seed the cache");

        partial.call("_set_draft_caba_move_vals", &[], &Object::new()).await.expect("_set_draft_caba_move_vals");
        let stored = partial.get("draft_caba_move_vals").await.expect("draft_caba_move_vals");
        assert!(stored.as_str().expect("the JSON text").contains("\"debit_caba_lines\""));
    }
}
