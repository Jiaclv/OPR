//! The inverse methods of `AccountMove`
//! (`odoo/addons/account/models/account_move.py` lines 2718-2825). The
//! `_inverse_*` methods of the Python file run when their field is written;
//! several of them also carry an `@api.onchange` decorator (kept on the
//! registration in the entry file).
//!
//! `_conditional_add_to_compute` (account_move.py:8264, unit
//! account-mdl-account_move_7) takes a Python predicate, which cannot cross
//! the dynamic-call boundary; the affected methods stop at the `todo!()` for
//! that part (see the status file).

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
        todo!(
            "TODO(port): account_move.py:2722 uses account.move._disable_recursion (unit \
             account-mdl-account_move_7) and account.move._sync_dynamic_line (unit \
             account-mdl-account_move_4) — two @contextmanager whose guarded body cannot \
             cross the dynamic-call boundary; the body then adjusts the tax-group lines \
             from move.tax_totals['subtotals'] and ends with self._compute_amount()"
        );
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
        todo!(
            "TODO(port): account_move.py:2787 uses account.move._conditional_add_to_compute (unit \
             account-mdl-account_move_7) — its predicate argument cannot cross the dynamic-call \
             boundary; it marks 'journal_id' for recomputation when \
             `not m.journal_id.filtered_domain(self.env['account.journal']._check_company_domain(m.company_id))`"
        );
    }
}

method! {
    /// `_inverse_currency_id(self)` (account_move.py:2792), `@api.onchange('currency_id')`.
    pub async fn _inverse_currency_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        todo!(
            "TODO(port): account_move.py:2793 uses account.move._conditional_add_to_compute (unit \
             account-mdl-account_move_7) — its predicate argument cannot cross the dynamic-call \
             boundary; it marks 'currency_id' of (self.line_ids | self.invoice_line_ids) for \
             recomputation when `l.move_id.is_invoice(True) and l.move_id.currency_id != l.currency_id`"
        );
    }
}

method! {
    /// `_inverse_journal_id(self)` (account_move.py:2799), `@api.onchange('journal_id')`.
    pub async fn _inverse_journal_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        todo!(
            "TODO(port): account_move.py:2800 uses account.move._conditional_add_to_compute (unit \
             account-mdl-account_move_7) — its predicate argument cannot cross the dynamic-call \
             boundary; it marks 'company_id' (`not m.company_id or m.company_id != \
             m.journal_id.company_id`) and 'currency_id' (`not m.currency_id or \
             m.journal_id.currency_id and m.currency_id != m.journal_id.currency_id`) for recomputation"
        );
    }
}

method! {
    /// `_inverse_payment_reference(self)` (account_move.py:2810), `@api.onchange('payment_reference')`.
    pub async fn _inverse_payment_reference(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        todo!(
            "TODO(port): account_move.py:2811 uses account.move._conditional_add_to_compute (unit \
             account-mdl-account_move_7) — its predicate argument cannot cross the dynamic-call \
             boundary; it marks 'name' of self.line_ids for recomputation when \
             `line.display_type == 'payment_term'`"
        );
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
        todo!(
            "TODO(port): account_move.py:2817 uses account.move._conditional_add_to_compute (unit \
             account-mdl-account_move_7) — its predicate argument cannot cross the dynamic-call \
             boundary; it marks 'name' of self.line_ids for recomputation when \
             `l.display_type == 'payment_term'`"
        );
    }
}

method! {
    /// `_inverse_name(self)` (account_move.py:2821).
    pub async fn _inverse_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        todo!(
            "TODO(port): account_move.py:2822 uses account.move._conditional_add_to_compute (unit \
             account-mdl-account_move_7) — its predicate argument cannot cross the dynamic-call \
             boundary; it marks 'payment_reference' for recomputation when \
             `move.name and move.name != '/'`, and is followed by \
             `self._update_sequence_made_gap()` (account_move.py:2825, unit \
             account-mdl-account_move_6)"
        );
    }
}
