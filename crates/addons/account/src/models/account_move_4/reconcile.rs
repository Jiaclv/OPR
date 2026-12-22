//! Port of `odoo/addons/account/models/account_move.py` lines 4282-4349 (unit
//! account-mdl-account_move_4): the tax cash basis collector of
//! `AccountMove`.

use std::collections::HashSet;

use odoo::prelude::*;

use odoo_orm::identifiers::Id;
use odoo_orm::method::{Params, Ret};

use super::{ret_records, ret_value};

odoo_orm::method! {
    /// `_collect_tax_cash_basis_values()` (account_move.py:4282): collect all
    /// information needed to create the tax cash basis journal entries:
    /// - Determine if a tax cash basis journal entry is needed.
    /// - Compute the lines to be processed and the amounts needed to compute
    ///   a percentage.
    ///
    /// :return: A dictionary:
    ///     * move:                     The current account.move record passed as parameter.
    ///     * to_process_lines:         A tuple (caba_treatment, line) where:
    ///                                     - caba_treatment is either 'tax' or 'base', depending on what should
    ///                                       be considered on the line when generating the caba entry.
    ///                                       For example, a line with tax_ids=caba and tax_line_id=non_caba
    ///                                       will have a 'base' caba treatment, as we only want to treat its base
    ///                                       part in the caba entry (the tax part is already exigible on the invoice)
    ///                                     - line is an account.move.line record being not exigible on the tax report.
    ///     * currency:                 The currency on which the percentage has been computed.
    ///     * total_balance:            sum(payment_term_lines.mapped('balance').
    ///     * total_residual:           sum(payment_term_lines.mapped('amount_residual').
    ///     * total_amount_currency:    sum(payment_term_lines.mapped('amount_currency').
    ///     * total_residual_currency:  sum(payment_term_lines.mapped('amount_residual_currency').
    ///     * is_fully_paid:            A flag indicating the current move is now fully paid.
    ///
    /// Deviation: the dict of the Python return carries recordsets (`move`,
    /// the lines of `to_process_lines`, `currency`); a recordset cannot travel
    /// inside a `Value` (contract §13), so the port carries their **ids**
    /// (`False` for an empty many2one) under the same keys.
    pub(crate) async fn _collect_tax_cash_basis_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;

        let mut total_balance = 0.0;
        let mut total_residual = 0.0;
        let mut total_amount_currency = 0.0;
        let mut total_residual_currency = 0.0;
        let mut to_process_lines: Vec<Value> = Vec::new();
        let mut currencies: HashSet<Id> = HashSet::new();
        let mut has_term_lines = false;
        for line in recs.recs("line_ids").await?.iter() {
            let account_type = line.recs("account_id").await?.get("account_type").await?.to_string();
            if account_type == "asset_receivable" || account_type == "liability_payable" {
                let balance = line.get("balance").await?.to_f64().unwrap_or(0.0);
                let sign = if balance > 0.0 { 1.0 } else { -1.0 };
                let currency = line.recs("currency_id").await?;
                if let Some(id) = currency.ids().first() {
                    currencies.insert(id.clone());
                }
                has_term_lines = true;
                total_balance += sign * balance;
                total_residual += sign * line.get("amount_residual").await?.to_f64().unwrap_or(0.0);
                total_amount_currency += sign * line.get("amount_currency").await?.to_f64().unwrap_or(0.0);
                total_residual_currency += sign * line.get("amount_residual_currency").await?.to_f64().unwrap_or(0.0);
            } else {
                // Python: `line.tax_line_id.tax_exigibility == 'on_payment'`
                let tax_line_exigibility = line.recs("tax_line_id").await?.get("tax_exigibility").await?;
                if tax_line_exigibility.py_eq(&v!("on_payment")) {
                    to_process_lines.push(Value::Tuple(vec![
                        v!("tax"),
                        super::rec_ids_value_of(&line)?,
                    ]));
                    let currency = line.recs("currency_id").await?;
                    if let Some(id) = currency.ids().first() {
                        currencies.insert(id.clone());
                    }
                } else {
                    // Python: `'on_payment' in line.tax_ids.flatten_taxes_hierarchy().mapped('tax_exigibility')`
                    let taxes = line.recs("tax_ids").await?;
                    let flattened = ret_records(
                        taxes.call("flatten_taxes_hierarchy", &[], &Object::new()).await?,
                        "account.tax.flatten_taxes_hierarchy",
                    )?;
                    let exigibilities = flattened.mapped("tax_exigibility").await?;
                    if exigibilities.iter().any(|value| value.py_eq(&v!("on_payment"))) {
                        to_process_lines.push(Value::Tuple(vec![
                            v!("base"),
                            super::rec_ids_value_of(&line)?,
                        ]));
                        let currency = line.recs("currency_id").await?;
                        if let Some(id) = currency.ids().first() {
                            currencies.insert(id.clone());
                        }
                    }
                }
            }
        }

        if to_process_lines.is_empty() || !has_term_lines {
            return Ok(Ret::None);
        }

        // Compute the currency on which made the percentage.
        let currency = if currencies.len() == 1 {
            currencies.iter().next().cloned()
        } else {
            // Don't support the case where there is multiple involved currencies.
            return Ok(Ret::None);
        };
        let currency = recs.model("res.currency").browse(vec![currency.expect("len checked above")]);

        // Determine whether the move is now fully paid.
        // Python: `self.company_id.currency_id.is_zero(values['total_residual'])
        //          or values['currency'].is_zero(values['total_residual_currency'])`
        let company_currency = recs.recs("company_id").await?.recs("currency_id").await?;
        let is_fully_paid = ret_value(
            company_currency.call("is_zero", &[Value::from(total_residual)], &Object::new()).await?,
            "res.currency.is_zero",
        )?
        .is_truthy()
            || ret_value(
                currency.call("is_zero", &[Value::from(total_residual_currency)], &Object::new()).await?,
                "res.currency.is_zero",
            )?
            .is_truthy();

        Ok(Ret::Value(Value::Object(vals! {
            "move": recs.id()?.to_value(),
            "to_process_lines": Value::from_vec(to_process_lines),
            "total_balance": total_balance,
            "total_residual": total_residual,
            "total_amount_currency": total_amount_currency,
            "total_residual_currency": total_residual_currency,
            "currency": super::m2o_id_of(&currency),
            "is_fully_paid": is_fully_paid,
        })))
    }
}
