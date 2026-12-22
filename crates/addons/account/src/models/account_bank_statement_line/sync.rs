//! Port of `odoo/addons/account/models/account_bank_statement_line.py`
//! lines 762-889: the synchronization `account.bank.statement.line` ←→
//! `account.move` (unit account-mdl-account_bank_statement_line).

use odoo::prelude::*;

use odoo_orm::method::{Params, Ret};

use super::helpers::{prepare_move_line_default_vals_impl, seek_for_lines_impl};
use super::{m2o_id_value, rec_ids_value_of, ret_value};

// ---------------------------------------------------------------------------
// SYNCHRONIZATION account.bank.statement.line <-> account.move
// (account_bank_statement_line.py:762-889).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_synchronize_from_moves(self, changed_fields)` (account_bank_statement_line.py:765):
    /// update the account.bank.statement.line regarding its related account.move.
    /// Also, check both models are still consistent.
    /// :param changed_fields: A set containing all modified fields on account.move.
    pub async fn _synchronize_from_moves(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let changed_fields: Vec<String> = p.get("changed_fields", Vec::new())?;
        p.done()?;
        if recs.env().context().get("skip_account_move_synchronization").is_some_and(Value::is_truthy) {
            return Ok(Ret::None);
        }

        for st_line in recs.with_context(vals! {"skip_account_move_synchronization": true}).iter() {
            let st_move = st_line.recs("move_id").await?;
            let mut move_vals_to_write = Object::new();
            let mut st_line_vals_to_write = Object::new();

            if changed_fields.iter().any(|field| field == "line_ids") {
                let (liquidity_lines, suspense_lines, other_lines) = seek_for_lines_impl(&st_line).await?;
                let journal = st_line.recs("journal_id").await?;
                let company_currency = journal.recs("company_id").await?.recs("currency_id").await?;
                let journal_currency_rec = journal.recs("currency_id").await?;
                // Python: `journal_currency = st_line.journal_id.currency_id
                //          if st_line.journal_id.currency_id != company_currency else False`
                let journal_currency = if journal_currency_rec != company_currency {
                    Some(journal_currency_rec)
                } else {
                    None
                };

                if liquidity_lines.len() != 1 {
                    let display_name = st_line.recs("move_id").await?.get("display_name").await?;
                    return Err(OdooError::user(format!(
                        "The journal entry {} reached an invalid state regarding its related bank transaction.\n\
                         To be consistent, the journal entry must always have exactly one journal item \
                         involving the bank/cash account.",
                        display_name.to_string(),
                    )));
                }

                st_line_vals_to_write.insert("payment_ref".to_string(), liquidity_lines.get("name").await?);
                st_line_vals_to_write.insert(
                    "partner_id".to_string(),
                    m2o_id_value(&liquidity_lines.recs("partner_id").await?),
                );

                // Update 'amount' according to the liquidity line.

                match &journal_currency {
                    Some(_journal_currency) => {
                        st_line_vals_to_write
                            .insert("amount".to_string(), liquidity_lines.get("amount_currency").await?);
                    }
                    None => {
                        st_line_vals_to_write.insert("amount".to_string(), liquidity_lines.get("balance").await?);
                    }
                }

                if suspense_lines.len() > 1 {
                    let display_name = st_line.recs("move_id").await?.get("display_name").await?;
                    return Err(OdooError::user(format!(
                        "{} reached an invalid state regarding its related bank transaction.\n\
                         To be consistent, the journal entry must always have exactly one suspense line.",
                        display_name.to_string(),
                    )));
                } else if suspense_lines.len() == 1 {
                    let suspense_currency = suspense_lines.recs("currency_id").await?;
                    if matches!(&journal_currency, Some(journal_currency) if suspense_currency == *journal_currency)
                    {
                        // The suspense line is expressed in the journal's currency
                        // meaning the foreign currency set on the statement line is no
                        // longer needed.

                        st_line_vals_to_write.insert("amount_currency".to_string(), v!(0.0));
                        st_line_vals_to_write.insert("foreign_currency_id".to_string(), Value::Bool(false));
                    } else if journal_currency.is_none() && suspense_currency == company_currency {
                        // Don't set a specific foreign currency on the statement line.

                        st_line_vals_to_write.insert("amount_currency".to_string(), v!(0.0));
                        st_line_vals_to_write.insert("foreign_currency_id".to_string(), Value::Bool(false));
                    } else if other_lines.is_empty() {
                        // Update the statement line regarding the foreign currency of
                        // the suspense line.

                        let amount_currency = suspense_lines
                            .get("amount_currency")
                            .await?
                            .to_f64()
                            .ok_or_else(|| OdooError::internal("suspense line amount_currency is not a float"))?;
                        st_line_vals_to_write.insert("amount_currency".to_string(), Value::from(-amount_currency));
                        st_line_vals_to_write
                            .insert("foreign_currency_id".to_string(), m2o_id_value(&suspense_currency));
                    }
                }

                // Python: `(st_line.foreign_currency_id or journal_currency or
                //          company_currency).id`
                let foreign_currency = st_line.recs("foreign_currency_id").await?;
                let currency = if !foreign_currency.is_empty() {
                    foreign_currency
                } else if let Some(journal_currency) = &journal_currency {
                    journal_currency.clone()
                } else {
                    company_currency.clone()
                };
                move_vals_to_write
                    .insert("partner_id".to_string(), m2o_id_value(&liquidity_lines.recs("partner_id").await?));
                move_vals_to_write.insert("currency_id".to_string(), m2o_id_value(&currency));
            }

            // Python: `move.with_context(skip_readonly_check=True).write(
            //              move._cleanup_write_orm_values(move, move_vals_to_write))`
            let cleaned_move_vals = ret_value(
                recs.model("account.move")
                    .call(
                        "_cleanup_write_orm_values",
                        &[rec_ids_value_of(&st_move)?, Value::Object(move_vals_to_write)],
                        &Object::new(),
                    )
                    .await?,
                "account.move._cleanup_write_orm_values",
            )?;
            st_move.with_context(vals! {"skip_readonly_check": true})
                .write(Object::from_value(&cleaned_move_vals)?)
                .await?;
            // Python: `st_line.write(move._cleanup_write_orm_values(st_line,
            //                        st_line_vals_to_write))`
            let cleaned_st_line_vals = ret_value(
                recs.model("account.move")
                    .call(
                        "_cleanup_write_orm_values",
                        &[rec_ids_value_of(&st_move)?, Value::Object(st_line_vals_to_write)],
                        &Object::new(),
                    )
                    .await?,
                "account.move._cleanup_write_orm_values",
            )?;
            st_line.write(Object::from_value(&cleaned_st_line_vals)?).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_synchronize_to_moves(self, changed_fields)` (account_bank_statement_line.py:850):
    /// update the account.move regarding the modified
    /// account.bank.statement.line.
    /// :param changed_fields: A list containing all modified fields on
    /// account.bank.statement.line.
    pub async fn _synchronize_to_moves(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let changed_fields: Vec<String> = p.get("changed_fields", Vec::new())?;
        p.done()?;
        if recs.env().context().get("skip_account_move_synchronization").is_some_and(Value::is_truthy) {
            return Ok(Ret::None);
        }

        const SYNC_FIELDS: [&str; 6] =
            ["payment_ref", "amount", "amount_currency", "foreign_currency_id", "currency_id", "partner_id"];
        if !changed_fields.iter().any(|field| SYNC_FIELDS.contains(&field.as_str())) {
            return Ok(Ret::None);
        }

        for st_line in recs.with_context(vals! {"skip_account_move_synchronization": true}).iter() {
            let (liquidity_lines, suspense_lines, other_lines) = seek_for_lines_impl(&st_line).await?;
            let journal = st_line.recs("journal_id").await?;
            // bypassing access rights restrictions for branch-specific users in a
            // branch company environment.
            let company_currency = journal.recs("company_id").await?.sudo(true).recs("currency_id").await?;
            let journal_currency_rec = journal.recs("currency_id").await?;
            let journal_currency = if journal_currency_rec != company_currency {
                Some(journal_currency_rec)
            } else {
                None
            };

            let line_vals_list = prepare_move_line_default_vals_impl(&st_line, None).await?;
            // Python: `[(1, liquidity_lines.id, line_vals_list[0])]` — the (1, id,
            // vals) update commands
            let mut line_ids_commands: Vec<Value> = Vec::new();
            line_ids_commands.push(Value::Tuple(vec![
                v!(1),
                m2o_id_value(&liquidity_lines),
                Value::Object(line_vals_list[0].clone()),
            ]));

            if !suspense_lines.is_empty() {
                line_ids_commands.push(Value::Tuple(vec![
                    v!(1),
                    m2o_id_value(&suspense_lines),
                    Value::Object(line_vals_list[1].clone()),
                ]));
            } else {
                line_ids_commands.push(Value::Tuple(vec![
                    v!(0),
                    v!(0),
                    Value::Object(line_vals_list[1].clone()),
                ]));
            }

            for line in other_lines.iter() {
                line_ids_commands.push(Value::Tuple(vec![v!(2), m2o_id_value(&line)]));
            }

            // Python: `(st_line.foreign_currency_id or journal_currency or
            //          company_currency).id`
            let foreign_currency = st_line.recs("foreign_currency_id").await?;
            let currency = if !foreign_currency.is_empty() {
                foreign_currency
            } else if let Some(journal_currency) = &journal_currency {
                journal_currency.clone()
            } else {
                company_currency.clone()
            };
            let mut st_line_vals = Object::new();
            st_line_vals.insert("currency_id".to_string(), m2o_id_value(&currency));
            st_line_vals.insert("line_ids".to_string(), Value::from_vec(line_ids_commands));
            let st_move = st_line.recs("move_id").await?;
            if st_move.recs("journal_id").await? != journal {
                st_line_vals.insert("journal_id".to_string(), m2o_id_value(&journal));
            }
            if st_move.recs("partner_id").await? != st_line.recs("partner_id").await? {
                st_line_vals.insert("partner_id".to_string(), m2o_id_value(&st_line.recs("partner_id").await?));
            }
            st_move.with_context(vals! {"skip_readonly_check": true}).write(st_line_vals).await?;
        }
        Ok(Ret::None)
    }
}
