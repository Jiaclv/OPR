//! Port of `odoo/addons/account/models/account_bank_statement_line.py`
//! lines 511-760: the helpers of `AccountBankStatementLine` — the bank
//! account lookup, the default journal/statement, the residual amounts, the
//! counterpart preparations and `_seek_for_lines`
//! (unit account-mdl-account_bank_statement_line).

use odoo::prelude::*;

use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;

use super::{
    ids_list_value_of, m2o_id_value, rec_ids_value_of, ret_records, ret_value, ids_of_value,
};

// ---------------------------------------------------------------------------
// Dynamic-call shorthands on res.currency (ported by the base addon).
// ---------------------------------------------------------------------------

/// `currency._convert(from_amount=.., to_currency=.., company=.., date=..)`
/// (res_currency.py:359): the dynamic call; the recordset arguments travel as
/// ids, the RPC convention of the dynamic calls (an empty recordset becomes
/// `None`, which the receiver reads as "no currency given").
pub(crate) async fn currency_convert(
    currency: &Records,
    from_amount: f64,
    to_currency: &Records,
    company: &Records,
    date: &Value,
) -> OdooResult<f64> {
    let single_id_or_null = |recs: &Records| -> Value {
        match recs.ids().first().and_then(|id| id.as_i64()) {
            Some(id) => Value::Int(id),
            None => Value::Null,
        }
    };
    let kwargs = vals! {
        "from_amount": from_amount,
        "to_currency": single_id_or_null(to_currency),
        "company": single_id_or_null(company),
        "date": date.clone(),
    };
    let ret = currency.call("_convert", &[], &kwargs).await?;
    ret_value(ret, "currency._convert")?
        .to_f64()
        .ok_or_else(|| OdooError::internal("currency._convert did not return a float"))
}

/// `currency.round(amount)` (res_currency.py:289): the dynamic call.
pub(crate) async fn currency_round(currency: &Records, amount: f64) -> OdooResult<f64> {
    let ret = currency.call("round", &[Value::from(amount)], &Object::new()).await?;
    ret_value(ret, "currency.round")?
        .to_f64()
        .ok_or_else(|| OdooError::internal("currency.round did not return a float"))
}

/// `currency.is_zero(amount)` (res_currency.py:321): the dynamic call.
pub(crate) async fn currency_is_zero(currency: &Records, amount: f64) -> OdooResult<bool> {
    let ret = currency.call("is_zero", &[Value::from(amount)], &Object::new()).await?;
    Ok(ret_value(ret, "currency.is_zero")?.is_truthy())
}

/// Python `sum(recordset.mapped(field))`: the sum of the float values.
pub(crate) fn sum_of(values: Vec<Value>) -> OdooResult<f64> {
    let mut total = 0.0f64;
    for value in values {
        total += value
            .to_f64()
            .ok_or_else(|| OdooError::internal("sum() of non-numeric values"))?;
    }
    Ok(total)
}

// ---------------------------------------------------------------------------
// ACTION METHODS / HELPERS (account_bank_statement_line.py:511-760).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_find_or_create_bank_account(self)` (account_bank_statement_line.py:521).
    pub async fn _find_or_create_bank_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let partner = recs.recs("partner_id").await?;
        if partner.is_empty() {
            return Ok(Ret::Records(recs.model("res.partner.bank")));
        }
        let skip = recs
            .model("ir.config_parameter")
            .sudo(true)
            .call("get_bool", &[v!("account.skip_create_bank_account_on_reconcile")], &Object::new())
            .await?;
        if ret_value(skip, "ir.config_parameter.get_bool")?.is_truthy() {
            let account_number = recs.get("account_number").await?;
            let company = recs.recs("company_id").await?;
            let domain = v!([
                v!(["account_number", "=", account_number]),
                v!(["partner_id", "=", m2o_id_value(&partner)]),
                v!(["company_id", "in", v!([Value::Bool(false), m2o_id_value(&company)])]),
            ]);
            let found = recs.model("res.partner.bank").search(&domain, 0, Some(1), None).await?;
            return Ok(Ret::Records(found));
        }
        let kwargs = vals! {
            "account_number": recs.get("account_number").await?,
            "partner": rec_ids_value_of(&partner)?,
            "company": rec_ids_value_of(&recs.recs("company_id").await?)?,
        };
        recs.model("res.partner.bank").call("_find_or_create_bank_account", &[], &kwargs).await
    }
}

odoo_orm::method! {
    /// `_get_default_amls_matching_domain(self, allow_draft=False)`
    /// (account_bank_statement_line.py:537).
    pub async fn _get_default_amls_matching_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let allow_draft: bool = p.get("allow_draft", false)?;
        p.done()?;
        recs.ensure_one()?;
        let company = recs.recs("company_id").await?;
        let root_id = company.recs("root_id").await?;
        let accounts = recs
            .model("account.account")
            .sudo(true)
            .search(
                &v!([
                    v!(["company_ids", "child_of", m2o_id_value(&root_id)]),
                    v!(["reconcile", "=", Value::Bool(true)]),
                ]),
                0,
                None,
                None,
            )
            .await?;
        let all_reconcilable_account_ids = ids_list_value_of(&accounts);
        let mut domain: Vec<Value> = Vec::new();
        if allow_draft {
            // Set if bank recon will display draft invoices/bills that have a partner.
            // Usually not applied when used by bank recon models (no suggestions & auto
            // matching for draft entries)
            // Python: `Domain.OR([state_domain, partnered_drafts_domain])`
            domain.push(v!("|"));
            domain.push(v!(["parent_state", "=", "posted"]));
            domain.push(v!(["parent_state", "=", "draft"]));
            domain.push(v!(["partner_id", "!=", Value::Bool(false)]));
        } else {
            domain.push(v!(["parent_state", "=", "posted"]));
        }
        let companies = recs
            .model("res.company")
            .search(&v!([v!(["id", "child_of", m2o_id_value(&company)])]), 0, None, None)
            .await?;
        domain.push(v!(["display_type", "not in", v!(["line_section", "line_subsection", "line_note"])]));
        // allow to match invoices from same or children companies to be consistant
        // with what's shown in the interface
        domain.push(v!(["company_id", "in", Value::from_vec(ids_list_value_of(&companies))]));
        // Reconciliation domain.
        domain.push(v!(["reconciled", "=", Value::Bool(false)]));
        // Domain to use the account_move_line__unreconciled_index
        domain.push(v!(["account_id", "in", Value::from_vec(all_reconcilable_account_ids)]));
        // Special domain for payments.
        domain.push(v!("|"));
        domain.push(v!(["account_id.account_type", "not in", v!(["asset_receivable", "liability_payable"])]));
        domain.push(v!(["payment_id", "=", Value::Bool(false)]));
        // Special domain for statement lines.
        domain.push(v!(["statement_line_id", "!=", recs.id()?.to_value()]));
        Ok(Ret::Value(Value::from_vec(domain)))
    }
}

odoo_orm::method! {
    /// `_get_default_journal(self)` (account_bank_statement_line.py:566) — `@api.model`.
    pub async fn _get_default_journal(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let journal_type = recs.env().context().get("journal_type").cloned().unwrap_or(v!("bank"));
        let company = recs.env().company().await?;
        let check = recs
            .model("account.journal")
            .call("_check_company_domain", &[rec_ids_value_of(&company)?], &Object::new())
            .await?;
        let check = ret_value(check, "account.journal._check_company_domain")?;
        let mut domain: Vec<Value> = check.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
        domain.push(Value::from_vec(vec![v!("type"), v!("="), journal_type]));
        let journals = recs.model("account.journal").search(&Value::from_vec(domain), 0, Some(1), None).await?;
        Ok(Ret::Records(journals))
    }
}

odoo_orm::method! {
    /// `_get_default_statement(self, journal_id=None, date=None)`
    /// (account_bank_statement_line.py:574) — `@api.model`.
    pub async fn _get_default_statement(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let journal_id: Option<Value> = p.opt("journal_id")?;
        let date: Option<Value> = p.opt("date")?;
        p.done()?;
        let journal_id = match journal_id {
            Some(value) if value.is_truthy() => value,
            _ => {
                // Python: `journal_id or self._get_default_journal().id`
                let journal = ret_records(
                    recs.call("_get_default_journal", &[], &Object::new()).await?,
                    "_get_default_journal",
                )?;
                m2o_id_value(&journal)
            }
        };
        // Python: `date or 'today'`
        let date = match date {
            Some(value) if value.is_truthy() => value,
            _ => v!("today"),
        };
        let domain = v!([
            v!(["journal_id", "=", journal_id]),
            v!(["date", "<=", date]),
        ]);
        let found = recs.search(&domain, 0, Some(1), None).await?;
        let statement = found.recs("statement_id").await?;
        if !statement.get("is_complete").await?.is_truthy() {
            return Ok(Ret::Records(statement));
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `_get_statement_line_residual_amounts` (account_bank_statement_line.py:585).
// ---------------------------------------------------------------------------

/// The body of `_get_statement_line_residual_amounts()`: retrieve the residual
/// amount for this line in terms of the transaction and company currency.
///
/// :return: (transaction_amount_residual, company_amount_residual)
pub(crate) async fn get_statement_line_residual_amounts_impl(recs: &Records) -> OdooResult<(f64, f64)> {
    recs.ensure_one()?;
    let (liquidity_lines, suspense_lines, _other_lines) = seek_for_lines_impl(recs).await?;

    let review_state = recs.get("review_state").await?;
    let (transaction_amount_residual, company_amount_residual) =
        if review_state == v!("todo") || review_state == v!("anomaly") {
            let foreign_currency = recs.recs("foreign_currency_id").await?;
            let transaction_amount_residual = if !foreign_currency.is_empty() {
                -recs.get("amount_currency").await?.to_f64().ok_or_else(|| {
                    OdooError::internal("statement line amount_currency is not a float")
                })?
            } else {
                -recs.get("amount").await?.to_f64().ok_or_else(|| {
                    OdooError::internal("statement line amount is not a float")
                })?
            };
            let company_amount_residual =
                -sum_of(liquidity_lines.mapped("balance").await?)?;
            (transaction_amount_residual, company_amount_residual)
        } else {
            (
                sum_of(suspense_lines.mapped("amount_residual_currency").await?)?,
                sum_of(suspense_lines.mapped("amount_residual").await?)?,
            )
        };
    Ok((transaction_amount_residual, company_amount_residual))
}

odoo_orm::method! {
    /// `_get_statement_line_residual_amounts(self)` (account_bank_statement_line.py:585).
    /// Retrieve the residual amount for this line in terms of the transaction and
    /// company currency.
    ///
    /// :return: (transaction_amount_residual, company_amount_residual)
    pub async fn _get_statement_line_residual_amounts(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let (transaction_amount_residual, company_amount_residual) =
            get_statement_line_residual_amounts_impl(recs).await?;
        Ok(Ret::Value(Value::Tuple(vec![
            Value::from(transaction_amount_residual),
            Value::from(company_amount_residual),
        ])))
    }
}

// ---------------------------------------------------------------------------
// `_get_accounting_amounts_and_currencies` (account_bank_statement_line.py:605).
// ---------------------------------------------------------------------------

/// The body of `_get_accounting_amounts_and_currencies()`: retrieve the
/// transaction amount, journal amount and the company amount with their
/// corresponding currencies from the journal entry linked to the statement
/// line. All returned amounts will be positive for an inbound transaction,
/// negative for an outbound one.
///
/// :return: (
///     transaction_amount, transaction_currency,
///     journal_amount, journal_currency,
///     company_amount, company_currency,
/// )
pub(crate) async fn get_accounting_amounts_and_currencies_impl(
    recs: &Records,
) -> OdooResult<(f64, Records, f64, Records, f64, Records)> {
    recs.ensure_one()?;
    let (liquidity_line, suspense_line, other_lines) = seek_for_lines_impl(recs).await?;
    let (transaction_amount, transaction_currency) = if !suspense_line.is_empty() && other_lines.is_empty()
    {
        (
            -suspense_line.get("amount_currency").await?.to_f64().ok_or_else(|| {
                OdooError::internal("suspense line amount_currency is not a float")
            })?,
            suspense_line.recs("currency_id").await?,
        )
    } else {
        // In case of to_check or partial reconciliation, we can't trust the suspense line.
        let foreign_currency = recs.recs("foreign_currency_id").await?;
        let transaction_amount = if !foreign_currency.is_empty() {
            recs.get("amount_currency").await?.to_f64().ok_or_else(|| {
                OdooError::internal("statement line amount_currency is not a float")
            })?
        } else {
            recs.get("amount").await?.to_f64().ok_or_else(|| {
                OdooError::internal("statement line amount is not a float")
            })?
        };
        let transaction_currency = if !foreign_currency.is_empty() {
            foreign_currency
        } else {
            liquidity_line.recs("currency_id").await?
        };
        (transaction_amount, transaction_currency)
    };
    Ok((
        transaction_amount,
        transaction_currency,
        sum_of(liquidity_line.mapped("amount_currency").await?)?,
        liquidity_line.recs("currency_id").await?,
        sum_of(liquidity_line.mapped("balance").await?)?,
        liquidity_line.recs("company_currency_id").await?,
    ))
}

odoo_orm::method! {
    /// `_get_accounting_amounts_and_currencies(self)` (account_bank_statement_line.py:605).
    /// Retrieve the transaction amount, journal amount and the company amount with
    /// their corresponding currencies from the journal entry linked to the
    /// statement line.
    /// All returned amounts will be positive for an inbound transaction, negative
    /// for an outbound one.
    ///
    /// The currency recordsets travel as ids, the RPC convention of the dynamic
    /// calls (the typed form is
    /// [`get_accounting_amounts_and_currencies_impl`]).
    ///
    /// :return: (
    ///     transaction_amount, transaction_currency,
    ///     journal_amount, journal_currency,
    ///     company_amount, company_currency,
    /// )
    pub async fn _get_accounting_amounts_and_currencies(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let (transaction_amount, transaction_currency, journal_amount, journal_currency, company_amount, company_currency) =
            get_accounting_amounts_and_currencies_impl(recs).await?;
        Ok(Ret::Value(Value::Tuple(vec![
            Value::from(transaction_amount),
            rec_ids_value_of(&transaction_currency)?,
            Value::from(journal_amount),
            rec_ids_value_of(&journal_currency)?,
            Value::from(company_amount),
            rec_ids_value_of(&company_currency)?,
        ])))
    }
}

// ---------------------------------------------------------------------------
// `_prepare_counterpart_amounts_using_st_line_rate`
// (account_bank_statement_line.py:634).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_prepare_counterpart_amounts_using_st_line_rate(self, currency, balance,
    /// amount_currency)` (account_bank_statement_line.py:634): convert the amounts
    /// passed as parameters to the statement line currency using the rates
    /// provided by the bank. The computed amounts are the one that could be set on
    /// the statement line as a counterpart journal item to fully paid the provided
    /// amounts as parameters.
    ///
    /// :param currency:        The currency in which is expressed 'amount_currency'.
    /// :param balance:         The amount expressed in company currency. Only needed
    ///                         when the currency passed as parameter is neither the
    ///                         statement line's foreign currency, neither the
    ///                         journal's currency.
    /// :param amount_currency: The amount expressed in the 'currency' passed as
    ///                         parameter.
    /// :return:                A python dictionary containing:
    ///     * balance:          The amount to consider expressed in company's currency.
    ///     * amount_currency:  The amount to consider expressed in statement line's
    ///                         foreign currency.
    ///
    /// The `currency` argument travels as an id, the RPC convention of the dynamic
    /// calls.
    pub async fn _prepare_counterpart_amounts_using_st_line_rate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let currency_value: Value = p.get("currency", Value::Null)?;
        let balance: f64 = p.get("balance", 0.0)?;
        let amount_currency: f64 = p.get("amount_currency", 0.0)?;
        p.done()?;
        let currency = recs.model("res.currency").browse(ids_of_value(&currency_value));
        let result = prepare_counterpart_amounts_using_st_line_rate_impl(
            recs,
            &currency,
            balance,
            amount_currency,
        )
        .await?;
        Ok(Ret::Value(Value::Object(result)))
    }
}

/// The body of `_prepare_counterpart_amounts_using_st_line_rate()`.
pub(crate) async fn prepare_counterpart_amounts_using_st_line_rate_impl(
    recs: &Records,
    currency: &Records,
    balance: f64,
    amount_currency: f64,
) -> OdooResult<Object> {
    recs.ensure_one()?;

    let (transaction_amount, transaction_currency, journal_amount, journal_currency, company_amount, company_currency) =
        get_accounting_amounts_and_currencies_impl(recs).await?;

    // Python: `journal_amount and abs(transaction_amount) / abs(journal_amount)`
    let rate_journal2foreign_curr = if journal_amount != 0.0 {
        transaction_amount.abs() / journal_amount.abs()
    } else {
        0.0
    };
    // Python: `company_amount and abs(journal_amount) / abs(company_amount)`
    let rate_comp2journal_curr = if company_amount != 0.0 {
        journal_amount.abs() / company_amount.abs()
    } else {
        0.0
    };

    let (trans_amount_currency, new_balance) = if *currency == transaction_currency {
        let trans_amount_currency = amount_currency;
        let journ_amount_currency = if rate_journal2foreign_curr != 0.0 {
            currency_round(&journal_currency, trans_amount_currency / rate_journal2foreign_curr).await?
        } else {
            0.0
        };
        let new_balance = if rate_comp2journal_curr != 0.0 {
            currency_round(&company_currency, journ_amount_currency / rate_comp2journal_curr).await?
        } else {
            0.0
        };
        (trans_amount_currency, new_balance)
    } else if *currency == journal_currency {
        let trans_amount_currency =
            currency_round(&transaction_currency, amount_currency * rate_journal2foreign_curr).await?;
        let new_balance = if rate_comp2journal_curr != 0.0 {
            currency_round(&company_currency, amount_currency / rate_comp2journal_curr).await?
        } else {
            0.0
        };
        (trans_amount_currency, new_balance)
    } else {
        let journ_amount_currency = currency_round(&journal_currency, balance * rate_comp2journal_curr).await?;
        let trans_amount_currency =
            currency_round(&transaction_currency, journ_amount_currency * rate_journal2foreign_curr).await?;
        (trans_amount_currency, balance)
    };

    let mut result = Object::new();
    result.insert("amount_currency".to_string(), Value::from(trans_amount_currency));
    result.insert("balance".to_string(), Value::from(new_balance));
    Ok(result)
}

// ---------------------------------------------------------------------------
// `_prepare_move_line_default_vals` (account_bank_statement_line.py:682).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_prepare_move_line_default_vals(self, counterpart_account_id=None)`
    /// (account_bank_statement_line.py:682): prepare the dictionary to create the
    /// default account.move.lines for the current
    /// account.bank.statement.line record.
    /// :return: A list of python dictionary to be passed to the
    /// account.move.line's 'create' method.
    pub async fn _prepare_move_line_default_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let counterpart_account_id: Option<Value> = p.opt("counterpart_account_id")?;
        p.done()?;
        let line_vals = prepare_move_line_default_vals_impl(recs, counterpart_account_id).await?;
        Ok(Ret::Value(Value::from_vec(
            line_vals.into_iter().map(Value::Object).collect::<Vec<_>>(),
        )))
    }
}

/// The body of `_prepare_move_line_default_vals()`.
pub(crate) async fn prepare_move_line_default_vals_impl(
    recs: &Records,
    counterpart_account_id: Option<Value>,
) -> OdooResult<Vec<Object>> {
    recs.ensure_one()?;

    let journal = recs.recs("journal_id").await?;
    let counterpart_account_id = match counterpart_account_id.filter(Value::is_truthy) {
        Some(id) => id,
        None => {
            // Python: `self.journal_id.suspense_account_id.id`
            m2o_id_value(&journal.recs("suspense_account_id").await?)
        }
    };

    if !counterpart_account_id.is_truthy() {
        let display_name = journal.get("display_name").await?;
        return Err(OdooError::user(format!(
            "You can't create a new bank transaction without a suspense account set on the {} journal.",
            display_name.to_string(),
        )));
    }

    // Python: `self.journal_id.company_id.sudo().currency_id`
    let journal_company = journal.recs("company_id").await?;
    let company_currency = journal_company.sudo(true).recs("currency_id").await?;
    let journal_currency_rec = journal.recs("currency_id").await?;
    let journal_currency = if journal_currency_rec.is_empty() {
        company_currency.clone()
    } else {
        journal_currency_rec
    };
    let foreign_currency_rec = recs.recs("foreign_currency_id").await?;
    let foreign_currency = if !foreign_currency_rec.is_empty() {
        foreign_currency_rec
    } else if !journal_currency.is_empty() {
        journal_currency.clone()
    } else {
        company_currency.clone()
    };

    let journal_amount = recs
        .get("amount")
        .await?
        .to_f64()
        .ok_or_else(|| OdooError::internal("statement line amount is not a float"))?;
    let transaction_amount = if foreign_currency == journal_currency {
        journal_amount
    } else {
        recs.get("amount_currency").await?.to_f64().ok_or_else(|| {
            OdooError::internal("statement line amount_currency is not a float")
        })?
    };
    let company_amount = if journal_currency == company_currency {
        journal_amount
    } else if foreign_currency == company_currency {
        transaction_amount
    } else {
        // Python: `journal_currency._convert(journal_amount, company_currency,
        //          self.journal_id.company_id, self.date)`
        currency_convert(
            &journal_currency,
            journal_amount,
            &company_currency,
            &journal_company,
            &recs.get("date").await?,
        )
        .await?
    };

    let move_id = recs.recs("move_id").await?;
    let partner_id = recs.recs("partner_id").await?;
    let default_account = journal.recs("default_account_id").await?;
    let payment_ref = recs.get("payment_ref").await?;

    let liquidity_line_vals = vals! {
        "name": payment_ref.clone(),
        "move_id": m2o_id_value(&move_id),
        "partner_id": m2o_id_value(&partner_id),
        "account_id": m2o_id_value(&default_account),
        "currency_id": m2o_id_value(&journal_currency),
        "amount_currency": journal_amount,
        // Python: `company_amount > 0 and company_amount or 0.0`
        "debit": if company_amount > 0.0 { company_amount } else { 0.0 },
        "credit": if company_amount < 0.0 { -company_amount } else { 0.0 },
    };

    // Create the counterpart line values.
    let counterpart_line_vals = vals! {
        "name": payment_ref,
        "account_id": counterpart_account_id,
        "move_id": m2o_id_value(&move_id),
        "partner_id": m2o_id_value(&partner_id),
        "currency_id": m2o_id_value(&foreign_currency),
        "amount_currency": -transaction_amount,
        "debit": if company_amount < 0.0 { -company_amount } else { 0.0 },
        "credit": if company_amount > 0.0 { company_amount } else { 0.0 },
    };
    Ok(vec![liquidity_line_vals, counterpart_line_vals])
}

// ---------------------------------------------------------------------------
// `_seek_for_lines` (account_bank_statement_line.py:739).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_seek_for_lines(self)` (account_bank_statement_line.py:739): helper used to
    /// dispatch the journal items between:
    /// - The lines using the liquidity account.
    /// - The lines using the transfer account.
    /// - The lines being not in one of the two previous categories.
    /// :return: (liquidity_lines, suspense_lines, other_lines)
    pub async fn _seek_for_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let (liquidity_lines, suspense_lines, other_lines) = seek_for_lines_impl(recs).await?;
        Ok(Ret::Value(Value::Tuple(vec![
            rec_ids_value_of(&liquidity_lines)?,
            rec_ids_value_of(&suspense_lines)?,
            rec_ids_value_of(&other_lines)?,
        ])))
    }
}

/// The body of `_seek_for_lines()`.
pub(crate) async fn seek_for_lines_impl(recs: &Records) -> OdooResult<(Records, Records, Records)> {
    let move_lines = recs.recs("move_id").await?.recs("line_ids").await?;
    let journal = recs.recs("journal_id").await?;
    let default_account = journal.recs("default_account_id").await?;
    let suspense_account = journal.recs("suspense_account_id").await?;
    let mut liquidity_lines = recs.model("account.move.line");
    let mut suspense_lines = recs.model("account.move.line");
    let mut other_lines = recs.model("account.move.line");

    for line in move_lines.iter() {
        let account = line.recs("account_id").await?;
        if account == default_account {
            liquidity_lines = liquidity_lines.concat_one(&line)?;
        } else if account == suspense_account {
            suspense_lines = suspense_lines.concat_one(&line)?;
        } else {
            other_lines = other_lines.concat_one(&line)?;
        }
    }
    if liquidity_lines.is_empty() {
        liquidity_lines = move_lines
            .filtered(|l| {
                Box::pin(async move {
                    let account_type = l.recs("account_id").await?.get("account_type").await?;
                    Ok(account_type == v!("asset_cash") || account_type == v!("liability_credit_card"))
                })
            })
            .await?;
        // Python: `other_lines -= liquidity_lines`
        other_lines = other_lines.difference(&liquidity_lines)?;
    }
    Ok((liquidity_lines, suspense_lines, other_lines))
}
