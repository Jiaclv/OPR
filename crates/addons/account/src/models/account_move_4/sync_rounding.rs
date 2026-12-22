//! Port of `odoo/addons/account/models/account_move.py` lines 3141-3303 (unit
//! account-mdl-account_move_4): the business models synchronization and the
//! cash rounding recompute of `AccountMove`.

use odoo::prelude::*;

use odoo_tools::float_utils::float_compare;

use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;

use super::{m2o_id_of, rec_ids_value_of, ret_value};

odoo_orm::method! {
    /// `_synchronize_business_models(changed_fields)` (account_move.py:3141):
    /// ensure the consistency between account.payment & account.move and
    /// account.bank.statement.line & account.move. To avoid cycling, the
    /// 'skip_account_move_synchronization' key is used through the context.
    ///
    /// :param changed_fields: A set containing all modified fields on account.move.
    pub(crate) async fn _synchronize_business_models(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let changed_fields: Vec<String> = p.get("changed_fields", Vec::new())?;
        p.done()?;
        if recs.env().context().get("skip_account_move_synchronization").is_some_and(Value::is_truthy) {
            return Ok(Ret::None);
        }
        let self_sudo = recs.sudo(true);
        let statement_line_ids = self_sudo.recs("statement_line_id").await?;
        let changed_fields_value = Value::from_vec(changed_fields.iter().map(|field| Value::from(field.as_str())));
        statement_line_ids
            .call("_synchronize_from_moves", &[changed_fields_value], &Object::new())
            .await?;
        Ok(Ret::None)
    }
}

/// The `_compute_cash_rounding` inner helper of `_recompute_cash_rounding_lines`
/// (account_move.py:3176): compute the amount differences due to the cash
/// rounding, both in the company's currency & the invoice's currency.
async fn compute_cash_rounding(recs: &Records, total_amount_currency: f64) -> OdooResult<(f64, f64)> {
    let cash_rounding = recs.recs("invoice_cash_rounding_id").await?;
    let currency_id = recs.recs("currency_id").await?;
    // Python: `self.invoice_cash_rounding_id.compute_difference(self.currency_id, total_amount_currency)`
    let difference = ret_value(
        cash_rounding
            .call(
                "compute_difference",
                &[rec_ids_value_of(&currency_id)?, Value::from(total_amount_currency)],
                &Object::new(),
            )
            .await?,
        "account.cash.rounding.compute_difference",
    )?
    .to_f64()
    .ok_or_else(|| OdooError::internal("compute_difference did not return a float"))?;
    let company_currency = recs.recs("company_id").await?.recs("currency_id").await?;
    if currency_id == company_currency {
        Ok((difference, difference))
    } else {
        // Python: `self.currency_id._convert(diff_amount_currency, self.company_id.currency_id,
        //           self.company_id, self.invoice_date or self.date)`
        let date = {
            let invoice_date = recs.get("invoice_date").await?;
            if invoice_date.is_truthy() {
                invoice_date
            } else {
                recs.get("date").await?
            }
        };
        let diff_balance = ret_value(
            currency_id
                .call(
                    "_convert",
                    &[
                        Value::from(difference),
                        rec_ids_value_of(&company_currency)?,
                        rec_ids_value_of(&recs.recs("company_id").await?)?,
                        date,
                    ],
                    &Object::new(),
                )
                .await?,
            "res.currency._convert",
        )?
        .to_f64()
        .ok_or_else(|| OdooError::internal("_convert did not return a float"))?;
        Ok((diff_balance, difference))
    }
}

/// The `_apply_cash_rounding` inner helper of `_recompute_cash_rounding_lines`
/// (account_move.py:3190): create or update the cash rounding line with the
/// given amounts.
async fn apply_cash_rounding(
    recs: &Records,
    diff_balance: f64,
    diff_amount_currency: f64,
    cash_rounding_line: &Records,
) -> OdooResult<()> {
    let commercial_partner = recs.recs("commercial_partner_id").await?;
    let company = recs.recs("company_id").await?;
    let company_currency = company.recs("currency_id").await?;
    let currency = recs.recs("currency_id").await?;
    let cash_rounding = recs.recs("invoice_cash_rounding_id").await?;
    let mut rounding_line_vals = vals! {
        "balance": diff_balance,
        "amount_currency": diff_amount_currency,
        "partner_id": m2o_id_of(&commercial_partner),
        "move_id": recs.id()?.to_value(),
        "currency_id": m2o_id_of(&currency),
        "company_id": m2o_id_of(&company),
        "company_currency_id": m2o_id_of(&company_currency),
        "display_type": "rounding",
    };

    let strategy = cash_rounding.get("strategy").await?.to_string();
    if strategy == "biggest_tax" {
        let mut biggest_tax_line: Option<Records> = None;
        for tax_line in recs.recs("line_ids").await?.filtered_field("tax_repartition_line_id").await?.iter() {
            let biggest = match &biggest_tax_line {
                Some(biggest) => {
                    let tax_balance = tax_line.get("balance").await?.to_f64().unwrap_or(0.0);
                    let biggest_balance = biggest.get("balance").await?.to_f64().unwrap_or(0.0);
                    tax_balance.abs() > biggest_balance.abs()
                }
                None => true,
            };
            if biggest {
                biggest_tax_line = Some(tax_line);
            }
        }
        // No tax found.
        let Some(biggest_tax_line) = biggest_tax_line else {
            return Ok(());
        };
        let tax_name = biggest_tax_line.get("name").await?.to_string();
        let tax_repartition_line = biggest_tax_line.recs("tax_repartition_line_id").await?;
        let tax_tags = biggest_tax_line.recs("tax_tag_ids").await?;
        let taxes = biggest_tax_line.recs("tax_ids").await?;
        rounding_line_vals.insert("name".to_string(), Value::from(format!("{tax_name} (rounding)")));
        rounding_line_vals.insert("account_id".to_string(), m2o_id_of(&biggest_tax_line.recs("account_id").await?));
        rounding_line_vals.insert("tax_repartition_line_id".to_string(), m2o_id_of(&tax_repartition_line));
        rounding_line_vals.insert(
            "tax_tag_ids".to_string(),
            Value::from_vec([Value::Tuple(vec![
                Value::Int(Command::Set.code()),
                Value::Int(0),
                Value::from_vec(tax_tags.int_ids()?),
            ])]),
        );
        rounding_line_vals.insert(
            "tax_ids".to_string(),
            Value::from_vec([Value::Tuple(vec![
                Value::Int(Command::Set.code()),
                Value::Int(0),
                Value::from_vec(taxes.int_ids()?),
            ])]),
        );
    } else if strategy == "add_invoice_line" {
        let is_loss = diff_balance > 0.0;
        let fname = if is_loss { "loss_account_id" } else { "profit_account_id" };
        let mut account_id = m2o_id_of(&cash_rounding.recs(fname).await?);
        if !account_id.is_truthy() {
            // Python: `self.env.user._is_internal() and cash_rounding.sudo(False).has_access('write')`
            let is_internal = ret_value(
                recs.env().user().call("_is_internal", &[], &Object::new()).await?,
                "res.users._is_internal",
            )?;
            let has_access = ret_value(
                cash_rounding.sudo(false).call("has_access", &[v!("write")], &Object::new()).await?,
                "has_access",
            )?;
            if is_internal.is_truthy() && has_access.is_truthy() {
                // Python: `raise RedirectWarning(message=..., action=self.invoice_cash_rounding_id._get_records_action(target='new'), button_text="Configure")`
                let display_name = cash_rounding.get("display_name").await?;
                let action = ret_value(
                    cash_rounding.call("_get_records_action", &[Value::Null], &vals! {"target": "new"}).await?,
                    "account.cash.rounding._get_records_action",
                )?;
                return Err(OdooError::RedirectWarning {
                    message: format!(
                        "The cash rounding method \"{}\" has no Profit/Loss Accounts set, so no rounding line can be added.",
                        display_name.to_string()
                    ),
                    action,
                    button_text: "Configure".to_string(),
                    additional_context: Value::Null,
                });
            } else {
                // Python: `self.env['account.account'].search([
                //     *self.env['account.account']._check_company_domain(self.env.company),
                //     ('internal_group', '=', 'expense' if is_loss else 'income'),
                // ], limit=1)`
                let account_model = recs.model("account.account");
                let check_company_domain = ret_value(
                    account_model
                        .call("_check_company_domain", &[rec_ids_value_of(&recs.env().company().await?)?], &Object::new())
                        .await?,
                    "account.account._check_company_domain",
                )?;
                let mut domain = check_company_domain
                    .as_slice()
                    .map(<[Value]>::to_vec)
                    .ok_or_else(|| OdooError::internal("_check_company_domain did not return a domain"))?;
                domain.push(Value::Tuple(vec![
                    v!("internal_group"),
                    v!("="),
                    Value::from(if is_loss { "expense" } else { "income" }),
                ]));
                let account = account_model.search(&Value::from_vec(domain), 0, Some(1), None).await?;
                account_id = m2o_id_of(&account);
                // Python: `cash_rounding[fname] = account`
                cash_rounding.set(fname, account_id.clone()).await?;
            }
        }
        rounding_line_vals.insert("name".to_string(), cash_rounding.get("name").await?);
        rounding_line_vals.insert("account_id".to_string(), account_id);
        rounding_line_vals.insert(
            "tax_ids".to_string(),
            Value::from_vec([Value::Tuple(vec![Value::Int(Command::Clear.code()), Value::Int(0)])]),
        );
    }

    // Create or update the cash rounding line.
    if !cash_rounding_line.is_empty() {
        cash_rounding_line.write(rounding_line_vals).await?;
    } else {
        recs.model("account.move.line").create(vec![rounding_line_vals]).await?;
    }
    Ok(())
}

odoo_orm::method! {
    /// `_recompute_cash_rounding_lines()` (account_move.py:3162): handle the
    /// cash rounding feature on invoices.
    ///
    /// In some countries, the smallest coins do not exist. For example, in
    /// Switzerland, there is no coin for 0.01 CHF. For this reason, if
    /// invoices are paid in cash, you have to round their total amount to the
    /// smallest coin that exists in the currency. For the CHF, the smallest
    /// coin is 0.05 CHF.
    ///
    /// There are two strategies for the rounding:
    ///
    /// 1) Add a line on the invoice for the rounding: The cash rounding line
    ///    is added as a new invoice line.
    /// 2) Add the rounding in the biggest tax amount: The cash rounding line
    ///    is added as a new tax line on the tax having the biggest balance.
    pub(crate) async fn _recompute_cash_rounding_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;

        let existing_cash_rounding_line = recs
            .recs("line_ids")
            .await?
            .filtered(|line| {
                Box::pin(async move {
                    let display_type = line.get("display_type").await?;
                    Ok(display_type.py_eq(&v!("rounding")))
                })
            })
            .await?;

        // The cash rounding has been removed.
        let cash_rounding = recs.recs("invoice_cash_rounding_id").await?;
        if cash_rounding.is_empty() {
            existing_cash_rounding_line.unlink().await?;
            return Ok(Ret::None);
        }

        // The cash rounding strategy has changed.
        let mut existing_cash_rounding_line = existing_cash_rounding_line;
        if !cash_rounding.is_empty() && !existing_cash_rounding_line.is_empty() {
            let strategy = cash_rounding.get("strategy").await?.to_string();
            // Python: `'biggest_tax' if existing_cash_rounding_line.tax_line_id else 'add_invoice_line'`
            let old_strategy = if existing_cash_rounding_line.recs("tax_line_id").await?.is_empty() {
                "add_invoice_line"
            } else {
                "biggest_tax"
            };
            if strategy != old_strategy {
                existing_cash_rounding_line.unlink().await?;
                existing_cash_rounding_line = recs.model("account.move.line").browse(());
            }
        }

        let others_lines = recs
            .recs("line_ids")
            .await?
            .filtered(|line| {
                Box::pin(async move {
                    let account_type = line.recs("account_id").await?.get("account_type").await?.to_string();
                    Ok(account_type != "asset_receivable" && account_type != "liability_payable")
                })
            })
            .await?
            .difference(&existing_cash_rounding_line)?;
        let total_amount_currency: f64 = others_lines
            .mapped("amount_currency")
            .await?
            .iter()
            .map(|value| value.to_f64().unwrap_or(0.0))
            .sum();

        let (diff_balance, diff_amount_currency) = compute_cash_rounding(recs, total_amount_currency).await?;

        // The invoice is already rounded.
        let currency = recs.recs("currency_id").await?;
        let balance_is_zero = ret_value(
            currency.call("is_zero", &[Value::from(diff_balance)], &Object::new()).await?,
            "res.currency.is_zero",
        )?;
        let amount_currency_is_zero = ret_value(
            currency.call("is_zero", &[Value::from(diff_amount_currency)], &Object::new()).await?,
            "res.currency.is_zero",
        )?;
        if balance_is_zero.is_truthy() && amount_currency_is_zero.is_truthy() {
            existing_cash_rounding_line.unlink().await?;
            return Ok(Ret::None);
        }

        // No update needed
        if !existing_cash_rounding_line.is_empty() {
            let rounding = currency.get("rounding").await?.to_f64().unwrap_or(1.0);
            let balance = existing_cash_rounding_line.get("balance").await?.to_f64().unwrap_or(0.0);
            let amount_currency = existing_cash_rounding_line.get("amount_currency").await?.to_f64().unwrap_or(0.0);
            if float_compare(balance, diff_balance, None, Some(rounding))? == 0
                && float_compare(amount_currency, diff_amount_currency, None, Some(rounding))? == 0
            {
                return Ok(Ret::None);
            }
        }

        apply_cash_rounding(recs, diff_balance, diff_amount_currency, &existing_cash_rounding_line).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_get_automatic_balancing_account()` (account_move.py:3298): small
    /// helper for special cases where we want to auto balance a move with a
    /// specific account.
    pub(crate) async fn _get_automatic_balancing_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let journal = recs.recs("journal_id").await?;
        let default_account = journal.recs("default_account_id").await?;
        if !default_account.is_empty() {
            return Ok(Ret::Value(m2o_id_of(&default_account)));
        }
        let suspense = recs.recs("company_id").await?.recs("account_journal_suspense_account_id").await?;
        // Python reads `.id`, which is `None` on an empty recordset; the port
        // carries `False` like every many2one value (see `m2o_id_of`).
        Ok(Ret::Value(m2o_id_of(&suspense)))
    }
}
