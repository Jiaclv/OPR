//! The inverse methods of `AccountMove`
//! (`odoo/addons/account/models/account_move.py` lines 2718-2825). The
//! `_inverse_*` methods of the Python file run when their field is written;
//! several of them also carry an `@api.onchange` decorator (kept on the
//! registration in the entry file).
//!
//! `_conditional_add_to_compute` (account_move.py:8264, unit
//! account-mdl-account_move_7) takes a Python predicate: it runs through its
//! closure-taking form [`crate::models::account_move_7::tooling
//! ::conditional_add_to_compute`]. The `_sync_dynamic_line` /
//! `_disable_recursion` pair of `_inverse_tax_totals` runs through the same
//! units' closure-taking forms.

use std::sync::Arc;
use std::sync::Mutex;

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::helpers::{call_value, ids_value, is_invoice};

method! {
    /// `_inverse_delivery_date(self)` (account_move.py:2718).
    pub async fn _inverse_delivery_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_tax_totals(self)` (account_move.py:2721): re-sync the
    /// payment-terms lines of the move from the manually edited tax totals,
    /// inside `_sync_dynamic_line` (account_move.py:3694) with
    /// `_disable_recursion` (account_move.py:8007) guarding it, and recompute
    /// the amounts at the end.
    pub async fn _inverse_tax_totals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `with self._disable_recursion({'records': self}, 'skip_invoice_sync') as disabled:`
        // (the deprecated container argument is unused; the defaults apply) —
        // `if disabled: return` ends the method here, the sync block below is
        // outside the guard.
        let disabled: bool = crate::models::account_move_7::tooling::disable_recursion(
            recs,
            &Value::Null,
            "skip_invoice_sync",
            Value::Null,
            Value::Bool(true),
            |disabled| async move { Ok(disabled) },
        )
        .await?;
        if disabled {
            return Ok(Ret::None);
        }
        // Python: `with self._sync_dynamic_line(
        //     existing_key_fname='term_key', needed_vals_fname='needed_terms',
        //     needed_dirty_fname='needed_terms_dirty', line_type='payment_term',
        //     container={'records': self}):`
        let container: crate::models::account_move_4::SyncContainer =
            Arc::new(Mutex::new(recs.clone()));
        crate::models::account_move_4::sync_dynamic_line::dynamic_line_impl(
            recs,
            crate::models::account_move_4::sync_stack::DynamicLineKeys {
                existing_key_fname: "term_key",
                needed_vals_fname: "needed_terms",
                needed_dirty_fname: "needed_terms_dirty",
                line_type: "payment_term",
            },
            &container,
            async {
                for move_ in recs.iter() {
                    if !is_invoice(&move_, true).await? {
                        continue;
                    }
                    // invoice_totals = move.tax_totals
                    let invoice_totals = move_.get("tax_totals").await?;
                    let subtotals = invoice_totals
                        .get("subtotals")
                        .and_then(Value::as_slice)
                        .ok_or_else(|| OdooError::internal("KeyError: tax_totals['subtotals']"))?;
                    for subtotal in subtotals {
                        let tax_groups = subtotal.get("tax_groups").and_then(Value::as_slice).ok_or_else(
                            || OdooError::internal("KeyError: subtotal['tax_groups']"),
                        )?;
                        for tax_group in tax_groups {
                            // tax_lines = move.line_ids.filtered(lambda line:
                            //     line.tax_group_id.id == tax_group['id'])
                            let group_id = tax_group
                                .get("id")
                                .cloned()
                                .ok_or_else(|| OdooError::internal("KeyError: tax_group['id']"))?;
                            let line_ids = move_.recs("line_ids").await?;
                            let tax_lines = line_ids
                                .filtered(|line| {
                                    let group_id = group_id.clone();
                                    Box::pin(async move {
                                        let line_group = line.recs("tax_group_id").await?;
                                        let line_group_id = if line_group.is_empty() {
                                            Value::Bool(false)
                                        } else {
                                            line_group.id()?.to_value()
                                        };
                                        Ok(line_group_id.py_eq(&group_id))
                                    })
                                })
                                .await?;
                            // if tax_lines:
                            if !tax_lines.is_empty() {
                                // first_tax_line = tax_lines[0]
                                let first_tax_line = tax_lines.iter().next().unwrap();
                                // tax_group_old_amount = sum(tax_lines.mapped('amount_currency'))
                                let mut tax_group_old_amount = 0.0;
                                for amount in tax_lines.mapped("amount_currency").await? {
                                    tax_group_old_amount += amount.to_f64().unwrap_or(0.0);
                                }
                                // sign = -1 if move.is_inbound() else 1
                                let is_inbound = call_value(
                                    move_.call("is_inbound", &[], &Object::new()).await?,
                                )
                                .is_truthy();
                                let sign = if is_inbound { -1.0 } else { 1.0 };
                                // delta_amount = (tax_group_old_amount
                                //     - tax_group.get('non_deductible_tax_amount_currency', 0.0))
                                //     * sign - tax_group['tax_amount_currency']
                                let non_deductible = tax_group
                                    .get("non_deductible_tax_amount_currency")
                                    .and_then(Value::as_f64)
                                    .unwrap_or(0.0);
                                let tax_amount_currency = tax_group
                                    .get("tax_amount_currency")
                                    .and_then(Value::as_f64)
                                    .ok_or_else(|| {
                                        OdooError::internal("KeyError: tax_group['tax_amount_currency']")
                                    })?;
                                let delta_amount =
                                    (tax_group_old_amount - non_deductible) * sign - tax_amount_currency;
                                // if not move.currency_id.is_zero(delta_amount):
                                let delta = Value::from(delta_amount);
                                let is_zero = call_value(
                                    move_
                                        .recs("currency_id")
                                        .await?
                                        .call("is_zero", &[delta.clone()], &Object::new())
                                        .await?,
                                )
                                .is_truthy();
                                if !is_zero {
                                    // first_tax_line.amount_currency -= delta_amount * sign
                                    let amount_currency =
                                        first_tax_line.get("amount_currency").await?.to_f64().unwrap_or(0.0);
                                    first_tax_line
                                        .set("amount_currency", amount_currency - delta_amount * sign)
                                        .await?;
                                }
                            }
                        }
                    }
                }
                // self._compute_amount()
                recs.call("_compute_amount", &[], &Object::new()).await?;
                Ok(())
            },
        )
        .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_amount_total(self)` (account_move.py:2751).
    pub async fn _inverse_amount_total(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for mv in recs.iter() {
            if mv.recs("line_ids").await?.len() != 2 || is_invoice(&mv, true).await? {
                continue;
            }
            let mut to_write: Vec<Value> = Vec::new();

            let amount_currency = mv.get("amount_total").await?.to_f64().unwrap_or(0.0).abs();
            // `move.currency_id._convert(amount_currency, move.company_currency_id,
            //  move.company_id, move.invoice_date or move.date)`
            let invoice_date = mv.get("invoice_date").await?;
            let date = mv.get("date").await?;
            let date = if invoice_date.is_truthy() { invoice_date } else { date };
            let currency = mv.recs("currency_id").await?;
            let balance = call_value(
                currency
                    .call(
                        "_convert",
                        &[
                            Value::from(amount_currency),
                            ids_value(&mv.recs("company_currency_id").await?),
                            ids_value(&mv.recs("company_id").await?),
                            date,
                        ],
                        &Object::new(),
                    )
                    .await?,
            )
            .to_f64()
            .unwrap_or(0.0);

            for line in mv.recs("line_ids").await?.iter() {
                let line_balance = line.get("balance").await?.to_f64().unwrap_or(0.0);
                let line_currency = line.recs("currency_id").await?;
                let not_zero = call_value(
                    line_currency
                        .call("is_zero", &[Value::from(balance - line_balance.abs())], &Object::new())
                        .await?,
                )
                .is_truthy();
                if !not_zero {
                    // `(1, line.id, {...})`
                    let mut line_vals = Object::new();
                    line_vals.insert(
                        "debit".to_string(),
                        Value::from(if line_balance > 0.0 { balance } else { 0.0 }),
                    );
                    line_vals.insert(
                        "credit".to_string(),
                        Value::from(if line_balance < 0.0 { balance } else { 0.0 }),
                    );
                    line_vals.insert(
                        "amount_currency".to_string(),
                        Value::from(if line_balance > 0.0 { amount_currency } else { -amount_currency }),
                    );
                    to_write.push(Value::Tuple(vec![
                        Value::Int(1),
                        line.id()?.to_value(),
                        Value::Object(line_vals),
                    ]));
                }
            }

            mv.write(vals! {"line_ids": Value::from_vec(to_write)}).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_partner_id(self)` (account_move.py:2772), `@api.onchange('partner_id')`.
    pub async fn _inverse_partner_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for invoice in recs.iter() {
            if is_invoice(&invoice, true).await? {
                let lines = invoice.recs("line_ids").await?;
                let all_lines = lines.concat_one(&invoice.recs("invoice_line_ids").await?)?;
                for line in all_lines.iter() {
                    if line.recs("partner_id").await? != invoice.recs("commercial_partner_id").await? {
                        line.set("partner_id", ids_value(&invoice.recs("commercial_partner_id").await?)).await?;
                        line.call("_inverse_partner_id", &[], &Object::new()).await?;
                    }
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_company_id(self)` (account_move.py:2781), `@api.onchange('company_id')`.
    pub async fn _inverse_company_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for mv in recs.iter() {
            // This can't be caught by a python constraint as it is only triggered at save and the compute method that
            // needs this data to be set correctly before saving
            if mv.recs("company_id").await?.is_empty() {
                return Err(OdooError::validation(
                    "We can't leave this document without any company. Please select a company for this document.",
                ));
            }
        }
        // Python: `self._conditional_add_to_compute('journal_id', lambda m: (
        //     not m.journal_id.filtered_domain(
        //         self.env['account.journal']._check_company_domain(m.company_id))))`
        crate::models::account_move_7::tooling::conditional_add_to_compute(
            recs,
            "journal_id",
            |m: &Records| {
                Box::pin(async move {
                    let journal = m.recs("journal_id").await?;
                    let company = m.recs("company_id").await?;
                    // self.env['account.journal']._check_company_domain(m.company_id)
                    let domain_value = call_value(
                        m.env()
                            .model("account.journal")
                            .call("_check_company_domain", &[ids_value(&company)], &Object::new())
                            .await?,
                    );
                    let filtered = journal
                        .filtered_domain(&odoo_orm::domains::Domain::new(&domain_value)?)
                        .await?;
                    Ok(filtered.is_empty())
                })
            },
        )
        .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_currency_id(self)` (account_move.py:2792), `@api.onchange('currency_id')`.
    pub async fn _inverse_currency_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `(self.line_ids | self.invoice_line_ids)._conditional_add_to_compute(
        //     'currency_id', lambda l: (l.move_id.is_invoice(True) and l.move_id.currency_id != l.currency_id))`
        let all_lines = recs
            .recs("line_ids")
            .await?
            .concat_one(&recs.recs("invoice_line_ids").await?)?;
        crate::models::account_move_7::tooling::conditional_add_to_compute(
            &all_lines,
            "currency_id",
            |l| {
                Box::pin(async move {
                    let mv = l.recs("move_id").await?;
                    Ok(is_invoice(&mv, true).await?
                        && mv.recs("currency_id").await? != l.recs("currency_id").await?)
                })
            },
        )
        .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_journal_id(self)` (account_move.py:2799), `@api.onchange('journal_id')`.
    pub async fn _inverse_journal_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `self._conditional_add_to_compute('company_id', lambda m: (
        //     not m.company_id or m.company_id != m.journal_id.company_id))`
        crate::models::account_move_7::tooling::conditional_add_to_compute(
            recs,
            "company_id",
            |m| {
                Box::pin(async move {
                    let company = m.recs("company_id").await?;
                    let journal_company = m.recs("journal_id").await?.recs("company_id").await?;
                    Ok(company.is_empty() || company != journal_company)
                })
            },
        )
        .await?;
        // Python: `self._conditional_add_to_compute('currency_id', lambda m: (
        //     not m.currency_id or m.journal_id.currency_id and m.currency_id != m.journal_id.currency_id))`
        crate::models::account_move_7::tooling::conditional_add_to_compute(
            recs,
            "currency_id",
            |m| {
                Box::pin(async move {
                    let currency = m.recs("currency_id").await?;
                    let journal = m.recs("journal_id").await?;
                    let journal_currency = journal.recs("currency_id").await?;
                    Ok(currency.is_empty()
                        || (!journal_currency.is_empty() && currency != journal_currency))
                })
            },
        )
        .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_payment_reference(self)` (account_move.py:2810), `@api.onchange('payment_reference')`.
    pub async fn _inverse_payment_reference(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `self.line_ids._conditional_add_to_compute('name', lambda line: (
        //     line.display_type == 'payment_term'))`
        let line_ids = recs.recs("line_ids").await?;
        crate::models::account_move_7::tooling::conditional_add_to_compute(
            &line_ids,
            "name",
            |line| Box::pin(async move { Ok(line.get("display_type").await? == v!("payment_term")) }),
        )
        .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_invoice_payment_term_id(self)` (account_move.py:2816),
    /// `@api.onchange('invoice_payment_term_id')`.
    pub async fn _inverse_invoice_payment_term_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `self.line_ids._conditional_add_to_compute('name', lambda l: (
        //     l.display_type == 'payment_term'))`
        let line_ids = recs.recs("line_ids").await?;
        crate::models::account_move_7::tooling::conditional_add_to_compute(
            &line_ids,
            "name",
            |line| Box::pin(async move { Ok(line.get("display_type").await? == v!("payment_term")) }),
        )
        .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_name(self)` (account_move.py:2821).
    pub async fn _inverse_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `self._conditional_add_to_compute('payment_reference', lambda move: (
        //     move.name and move.name != '/'))`
        crate::models::account_move_7::tooling::conditional_add_to_compute(
            recs,
            "payment_reference",
            |move_| {
                Box::pin(async move {
                    let name = move_.get("name").await?;
                    Ok(name.is_truthy() && name != v!("/"))
                })
            },
        )
        .await?;
        // Python: `self._update_sequence_made_gap()` (account_move.py:2825,
        // unit account-mdl-account_move_6)
        recs.call("_update_sequence_made_gap", &[], &Object::new()).await?;
        Ok(Ret::None)
    }
}
