//! The reconciliation preparation methods of `account.move.line` ported by
//! this unit (`odoo/addons/account/models/account_move_line.py` lines
//! 2531-2917): the residual amounts available per currency and the values of a
//! single partial reconciliation.
//!
//! Deviations forced by the dynamic-call convention (see the status file):
//! - `aml_values['aml']` and `res['debit_aml']`/`res['credit_aml']` carry the
//!   record ids instead of the recordsets;
//! - `shadowed_aml_values` and the returned `available_residual_per_currency`
//!   maps are keyed by the record id (Python keys them by recordsets).

use odoo::prelude::*;
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_orm::records::Records;

use super::helpers::{
    call_recs, currency_get_conversion_rate, currency_is_zero, currency_round, ids_of_value,
    ret_value,
};

/// The key of a currency record in the per-currency maps (Python keys them by
/// the recordsets; the port by the id, the JSON convention for map keys).
fn currency_key(currency: &Records) -> String {
    match currency.ids().first() {
        Some(id) => id.to_value().to_string(),
        None => "False".to_string(),
    }
}

method! {
    /// `_prepare_move_line_residual_amounts(self, aml_values, counterpart_currency,
    /// shadowed_aml_values=None, other_aml_values=None)` (account_move_line.py:2532)
    /// — `@api.model`: Prepare the available residual amounts for each currency.
    ///
    /// :param aml_values: The values of account.move.line to consider (its
    ///   ``aml`` key carries the record ids).
    /// :param counterpart_currency: The currency of the opposite line this
    ///   line will be reconciled with (its ids, or `None`).
    /// :param shadowed_aml_values: A mapping aml id -> dictionary to replace
    ///   some original aml values to something else. This is usefull if you
    ///   want to preview the reconciliation before doing some changes on amls
    ///   like changing a date or an account.
    /// :param other_aml_values: The other aml values to be reconciled with the
    ///   current one.
    /// :return: A mapping currency id -> dictionary containing:
    ///     * residual: The residual amount left for this currency.
    ///     * rate:     The rate applied regarding the company's currency.
    pub async fn _prepare_move_line_residual_amounts(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret> {
        let mut p = Params::new(args, kwargs);
        let aml_values: Object = p.get("aml_values", Object::new())?;
        let counterpart_currency: Value = p.get("counterpart_currency", Value::Null)?;
        let shadowed_aml_values: Option<Object> = p.opt("shadowed_aml_values")?;
        let other_aml_values: Option<Object> = p.opt("other_aml_values")?;
        p.done()?;
        let counterpart_currency =
            recs.model("res.currency").browse(ids_of_value(&counterpart_currency));
        let residual_amounts = prepare_move_line_residual_amounts_impl(
            recs,
            &aml_values,
            &counterpart_currency,
            shadowed_aml_values.as_ref(),
            other_aml_values.as_ref(),
        )
        .await?;
        Ok(Ret::Value(Value::Object(residual_amounts)))
    }
}

/// The typed body of `_prepare_move_line_residual_amounts`: the returned map
/// is keyed by the currency id (see the module header).
pub(crate) async fn prepare_move_line_residual_amounts_impl(
    recs: &Records,
    aml_values: &Object,
    counterpart_currency: &Records,
    shadowed_aml_values: Option<&Object>,
    other_aml_values: Option<&Object>,
) -> OdooResult<Object> {
    // def get_odoo_rate(aml, other_aml, currency): ...
    let get_odoo_rate = |aml: &Records, other_aml: &Records, currency: &Records| {
        let shadowed_aml_values = shadowed_aml_values.cloned();
        let aml = aml.clone();
        let other_aml = other_aml.clone();
        let currency = currency.clone();
        let recs = recs.clone();
        Box::pin(async move {
            // if forced_rate := self.env.context.get('forced_rate_from_register_payment'):
            //     return forced_rate
            if let Some(forced_rate) =
                recs.env().context().get("forced_rate_from_register_payment").filter(|rate| rate.is_truthy())
            {
                return Ok::<Value, OdooError>(forced_rate.clone());
            }
            // if other_aml and not self.is_payment(aml) and self.is_payment(other_aml):
            //     return get_accounting_rate(other_aml, currency)
            if !other_aml.is_empty() && !is_payment(&recs, &aml).await? && is_payment(&recs, &other_aml).await? {
                return Ok(get_accounting_rate(&recs, &other_aml, &currency, shadowed_aml_values.as_ref())
                    .await?
                    .map(Value::from)
                    .unwrap_or(Value::Null));
            }
            // if aml.move_id.is_invoice(include_receipts=True):
            //     exchange_rate_date = aml.move_id.invoice_date
            // else:
            //     exchange_rate_date = aml._get_reconciliation_aml_field_value('date', shadowed_aml_values)
            let move_recs = aml.recs("move_id").await?;
            let exchange_rate_date = if super::helpers::is_invoice(&move_recs, true).await? {
                move_recs.get("invoice_date").await?
            } else {
                aml_field_value(&aml, "date", shadowed_aml_values.as_ref()).await?
            };
            // return currency._get_conversion_rate(aml.company_currency_id, currency,
            //     aml.company_id, exchange_rate_date)
            let company_currency = aml.recs("company_currency_id").await?;
            let company = aml.recs("company_id").await?;
            Ok(Value::from(
                currency_get_conversion_rate(
                    &currency,
                    &company_currency,
                    &currency,
                    &company,
                    &exchange_rate_date,
                )
                .await?,
            ))
        })
    };

    // def get_accounting_rate(aml, currency): ...
    // (a free async fn below, so both closures can use it)

    // aml = aml_values['aml']
    let aml_value = aml_values.get("aml").cloned().ok_or_else(|| {
        OdooError::internal("KeyError: 'aml' (in _prepare_move_line_residual_amounts)")
    })?;
    let aml = recs.browse(ids_of_value(&aml_value));
    // other_aml = (other_aml_values or {}).get('aml')
    let other_aml = recs.browse(match other_aml_values.and_then(|values| values.get("aml")) {
        Some(aml) => ids_of_value(aml),
        None => Vec::new(),
    });
    // remaining_amount_curr = aml_values['amount_residual_currency']
    let remaining_amount_curr =
        aml_values.get("amount_residual_currency").cloned().ok_or_else(|| {
            OdooError::internal("KeyError: 'amount_residual_currency' (in _prepare_move_line_residual_amounts)")
        })?
        .to_f64()
        .unwrap_or(0.0);
    // remaining_amount = aml_values['amount_residual']
    let remaining_amount = aml_values
        .get("amount_residual")
        .cloned()
        .ok_or_else(|| OdooError::internal("KeyError: 'amount_residual' (in _prepare_move_line_residual_amounts)"))?
        .to_f64()
        .unwrap_or(0.0);
    // company_currency = aml.company_currency_id
    let company_currency = aml.recs("company_currency_id").await?;
    // currency = aml._get_reconciliation_aml_field_value('currency_id', shadowed_aml_values)
    let currency_value = aml_field_value(&aml, "currency_id", shadowed_aml_values).await?;
    let currency = recs.model("res.currency").browse(ids_of_value(&currency_value));
    // account = aml._get_reconciliation_aml_field_value('account_id', shadowed_aml_values)
    let account_value = aml_field_value(&aml, "account_id", shadowed_aml_values).await?;
    let account = recs.model("account.account").browse(ids_of_value(&account_value));
    // has_zero_residual = company_currency.is_zero(remaining_amount)
    let has_zero_residual = currency_is_zero(&company_currency, remaining_amount).await?;
    // has_zero_residual_currency = currency.is_zero(remaining_amount_curr)
    let has_zero_residual_currency = currency_is_zero(&currency, remaining_amount_curr).await?;
    // is_rec_pay_account = account.account_type in ('asset_receivable', 'liability_payable')
    let account_type = account.get("account_type").await?.to_string();
    let is_rec_pay_account = account_type == "asset_receivable" || account_type == "liability_payable";

    // available_residual_per_currency = {}
    let mut available_residual_per_currency = Object::new();

    // if not has_zero_residual:
    //     available_residual_per_currency[company_currency] = {'residual': remaining_amount, 'rate': 1}
    if !has_zero_residual {
        let mut values = Object::new();
        values.insert("residual".to_string(), Value::from(remaining_amount));
        values.insert("rate".to_string(), v!(1));
        available_residual_per_currency.insert(currency_key(&company_currency), Value::Object(values));
    }
    // if currency != company_currency and not has_zero_residual_currency:
    //     available_residual_per_currency[currency] = {
    //         'residual': remaining_amount_curr,
    //         'rate': get_accounting_rate(aml, currency),
    //     }
    if currency != company_currency && !has_zero_residual_currency {
        let rate = get_accounting_rate(recs, &aml, &currency, shadowed_aml_values).await?;
        let mut values = Object::new();
        values.insert("residual".to_string(), Value::from(remaining_amount_curr));
        values.insert("rate".to_string(), rate.map(Value::from).unwrap_or(Value::Null));
        available_residual_per_currency.insert(currency_key(&currency), Value::Object(values));
    }

    // if currency == company_currency and is_rec_pay_account and not has_zero_residual
    //        and counterpart_currency != company_currency:
    //     rate = get_odoo_rate(aml, other_aml, counterpart_currency)
    //     residual_in_foreign_curr = counterpart_currency.round(remaining_amount * rate)
    //     if not counterpart_currency.is_zero(residual_in_foreign_curr):
    //         available_residual_per_currency[counterpart_currency] = {
    //             'residual': residual_in_foreign_curr, 'rate': rate}
    let in_company = currency == company_currency
        && is_rec_pay_account
        && !has_zero_residual
        && counterpart_currency.clone() != company_currency;
    // elif currency == counterpart_currency and currency != company_currency
    //        and not has_zero_residual_currency:
    //     available_residual_per_currency[counterpart_currency] = {
    //         'residual': remaining_amount_curr, 'rate': get_accounting_rate(aml, currency)}
    let in_counterpart = currency == counterpart_currency.clone()
        && currency != company_currency
        && !has_zero_residual_currency;
    if in_company {
        let rate_value = get_odoo_rate(&aml, &other_aml, counterpart_currency).await?;
        let rate = rate_value.to_f64().unwrap_or(0.0);
        let residual_in_foreign_curr = currency_round(counterpart_currency, remaining_amount * rate).await?;
        if !currency_is_zero(counterpart_currency, residual_in_foreign_curr).await? {
            let mut values = Object::new();
            values.insert("residual".to_string(), Value::from(residual_in_foreign_curr));
            values.insert("rate".to_string(), rate_value);
            available_residual_per_currency.insert(currency_key(counterpart_currency), Value::Object(values));
        }
    } else if in_counterpart {
        let rate = get_accounting_rate(recs, &aml, &currency, shadowed_aml_values).await?;
        let mut values = Object::new();
        values.insert("residual".to_string(), Value::from(remaining_amount_curr));
        values.insert("rate".to_string(), rate.map(Value::from).unwrap_or(Value::Null));
        available_residual_per_currency.insert(currency_key(counterpart_currency), Value::Object(values));
    }
    Ok(available_residual_per_currency)
}

/// `aml._get_reconciliation_aml_field_value(field, shadowed_aml_values)`
/// (account_move_line.py:2524, the misc submodule): the shadowed value of
/// ``field`` or the field value itself. ``shadowed_aml_values`` is keyed by
/// the record id (see the module header).
async fn aml_field_value(aml: &Records, field: &str, shadowed_aml_values: Option<&Object>) -> OdooResult<Value> {
    let id_key = match aml.ids().first() {
        Some(id) => id.to_value().to_string(),
        None => String::new(),
    };
    if let Some(shadowed) = shadowed_aml_values.and_then(|map| map.get(&id_key)) {
        if let Some(value) = shadowed.as_object().and_then(|vals| vals.get(field)) {
            return Ok(value.clone());
        }
    }
    aml.get(field).await
}

/// `self.is_payment(aml)` (account_move_line.py:2521) through the chain.
async fn is_payment(recs: &Records, aml: &Records) -> OdooResult<bool> {
    let result = call_recs(
        recs.call("is_payment", &[super::helpers::ids_value(aml)], &Object::new()).await?,
        &recs.model("account.move.line"),
    );
    Ok(!result.is_empty())
}

/// `get_accounting_rate(aml, currency)` (account_move_line.py:2556): the
/// accounting rate of the line, `None` when either amount is zero.
async fn get_accounting_rate(
    recs: &Records,
    aml: &Records,
    currency: &Records,
    shadowed_aml_values: Option<&Object>,
) -> OdooResult<Option<f64>> {
    // balance = aml._get_reconciliation_aml_field_value('balance', shadowed_aml_values)
    let balance = aml_field_value(aml, "balance", shadowed_aml_values).await?.to_f64().unwrap_or(0.0);
    // amount_currency = aml._get_reconciliation_aml_field_value('amount_currency', shadowed_aml_values)
    let amount_currency =
        aml_field_value(aml, "amount_currency", shadowed_aml_values).await?.to_f64().unwrap_or(0.0);
    // if not aml.company_currency_id.is_zero(balance) and not currency.is_zero(amount_currency):
    //     return abs(amount_currency / balance)
    let company_currency = aml.recs("company_currency_id").await?;
    if !currency_is_zero(&company_currency, balance).await?
        && !currency_is_zero(currency, amount_currency).await?
    {
        return Ok(Some((amount_currency / balance).abs()));
    }
    let _ = recs;
    Ok(None)
}

method! {
    /// `_prepare_reconciliation_single_partial(self, debit_values, credit_values,
    /// shadowed_aml_values=None)` (account_move_line.py:2607) — `@api.model`:
    /// Prepare the values to create an account.partial.reconcile later when
    /// reconciling the dictionaries passed as parameters, each one representing
    /// an account.move.line.
    ///
    /// :param debit_values:  The values of account.move.line to consider for a
    ///   debit line (its ``aml`` key carries the record ids; the returned dict
    ///   carries the updated amounts back).
    /// :param credit_values: The values of account.move.line to consider for a
    ///   credit line.
    /// :param shadowed_aml_values: A mapping aml id -> dictionary to replace
    ///   some original aml values to something else. This is usefull if you
    ///   want to preview the reconciliation before doing some changes on amls
    ///   like changing a date or an account.
    /// :return: A dictionary:
    ///     * debit_values:     None if the line has nothing left to reconcile.
    ///     * credit_values:    None if the line has nothing left to reconcile.
    ///     * partial_values:   The newly computed values for the partial.
    ///     * exchange_values:  The values to create an exchange difference
    ///       linked to this partial.
    pub async fn _prepare_reconciliation_single_partial(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret> {
        let mut p = Params::new(args, kwargs);
        let debit_values: Object = p.get("debit_values", Object::new())?;
        let credit_values: Object = p.get("credit_values", Object::new())?;
        let shadowed_aml_values: Option<Object> = p.opt("shadowed_aml_values")?;
        p.done()?;
        let result = prepare_reconciliation_single_partial_impl(
            recs,
            debit_values,
            credit_values,
            shadowed_aml_values.as_ref(),
        )
        .await?;
        Ok(Ret::Value(Value::Object(result)))
    }
}

/// The typed body of `_prepare_reconciliation_single_partial` (see the
/// registered method for the shapes).
#[allow(clippy::too_many_lines)]
async fn prepare_reconciliation_single_partial_impl(
    recs: &Records,
    debit_values: Object,
    credit_values: Object,
    shadowed_aml_values: Option<&Object>,
) -> OdooResult<Object> {
    // res = {'debit_values': debit_values, 'credit_values': credit_values}
    let mut res = Object::new();
    res.insert("debit_values".to_string(), Value::Object(debit_values.clone()));
    res.insert("credit_values".to_string(), Value::Object(credit_values.clone()));
    let mut debit_values = debit_values;
    let mut credit_values = credit_values;

    // ==== Determine the currency in which the reconciliation will be done ====
    // debit_aml = debit_values['aml']
    let debit_aml = recs.browse(ids_of_value(
        debit_values.get("aml").ok_or_else(|| OdooError::internal("KeyError: 'aml' (debit_values)"))?,
    ));
    // credit_aml = credit_values['aml']
    let credit_aml = recs.browse(ids_of_value(
        credit_values.get("aml").ok_or_else(|| OdooError::internal("KeyError: 'aml' (credit_values)"))?,
    ));
    // debit_currency = debit_aml._get_reconciliation_aml_field_value('currency_id', shadowed_aml_values)
    let debit_currency = recs
        .model("res.currency")
        .browse(ids_of_value(&aml_field_value(&debit_aml, "currency_id", shadowed_aml_values).await?));
    // credit_currency = credit_aml._get_reconciliation_aml_field_value('currency_id', shadowed_aml_values)
    let credit_currency = recs
        .model("res.currency")
        .browse(ids_of_value(&aml_field_value(&credit_aml, "currency_id", shadowed_aml_values).await?));
    // company_currency = debit_aml.company_currency_id
    let company_currency = debit_aml.recs("company_currency_id").await?;

    // remaining_debit_amount_curr = debit_values['amount_residual_currency']
    let mut remaining_debit_amount_curr = debit_values
        .get("amount_residual_currency")
        .cloned()
        .ok_or_else(|| OdooError::internal("KeyError: 'amount_residual_currency' (debit_values)"))?
        .to_f64()
        .unwrap_or(0.0);
    // remaining_credit_amount_curr = credit_values['amount_residual_currency']
    let mut remaining_credit_amount_curr = credit_values
        .get("amount_residual_currency")
        .cloned()
        .ok_or_else(|| OdooError::internal("KeyError: 'amount_residual_currency' (credit_values)"))?
        .to_f64()
        .unwrap_or(0.0);
    // remaining_debit_amount = debit_values['amount_residual']
    let mut remaining_debit_amount = debit_values
        .get("amount_residual")
        .cloned()
        .ok_or_else(|| OdooError::internal("KeyError: 'amount_residual' (debit_values)"))?
        .to_f64()
        .unwrap_or(0.0);
    // remaining_credit_amount = credit_values['amount_residual']
    let mut remaining_credit_amount = credit_values
        .get("amount_residual")
        .cloned()
        .ok_or_else(|| OdooError::internal("KeyError: 'amount_residual' (credit_values)"))?
        .to_f64()
        .unwrap_or(0.0);

    // debit_available_residual_amounts = self._prepare_move_line_residual_amounts(
    //     debit_values, credit_currency, shadowed_aml_values=..., other_aml_values=credit_values)
    let debit_available = prepare_move_line_residual_amounts_impl(
        recs,
        &debit_values,
        &credit_currency,
        shadowed_aml_values,
        Some(&credit_values),
    )
    .await?;
    // credit_available_residual_amounts = self._prepare_move_line_residual_amounts(
    //     credit_values, debit_currency, shadowed_aml_values=..., other_aml_values=debit_values)
    let credit_available = prepare_move_line_residual_amounts_impl(
        recs,
        &credit_values,
        &debit_currency,
        shadowed_aml_values,
        Some(&debit_values),
    )
    .await?;

    // if self.env.context.get('no_exchange_difference'):
    //     recon_currency = company_currency
    // elif debit_currency != company_currency and debit_currency in debit_available_residual_amounts
    //        and debit_currency in credit_available_residual_amounts:
    //     recon_currency = debit_currency
    // elif credit_currency != company_currency and credit_currency in debit_available_residual_amounts
    //        and credit_currency in credit_available_residual_amounts:
    //     recon_currency = credit_currency
    // else:
    //     recon_currency = company_currency
    let no_exchange_difference =
        recs.env().context().get("no_exchange_difference").is_some_and(Value::is_truthy);
    let debit_key = currency_key(&debit_currency);
    let credit_key = currency_key(&credit_currency);
    let company_key = currency_key(&company_currency);
    let recon_key = if no_exchange_difference {
        company_key.clone()
    } else if debit_currency != company_currency
        && debit_available.contains_key(&debit_key)
        && credit_available.contains_key(&debit_key)
    {
        debit_key.clone()
    } else if credit_currency != company_currency
        && credit_available.contains_key(&credit_key)
        && debit_available.contains_key(&credit_key)
    {
        credit_key.clone()
    } else {
        company_key.clone()
    };
    let recon_currency = if recon_key == "False" {
        recs.model("res.currency").browse(())
    } else {
        recs.model("res.currency").browse(vec![Id::Db(recon_key.parse::<i64>().unwrap_or_default())])
    };

    // debit_recon_values = debit_available_residual_amounts.get(recon_currency)
    // credit_recon_values = credit_available_residual_amounts.get(recon_currency)
    let debit_recon_values = debit_available.get(&recon_key).cloned();
    let credit_recon_values = credit_available.get(&recon_key).cloned();

    // Check if there is something left to reconcile. Move to the next loop
    // iteration if not.
    // skip_reconciliation = False
    // if not debit_recon_values:
    //     res['debit_values'] = None
    //     skip_reconciliation = True
    // if not credit_recon_values:
    //     res['credit_values'] = None
    //     skip_reconciliation = True
    // if skip_reconciliation:
    //     return res
    let mut skip_reconciliation = false;
    if debit_recon_values.is_none() {
        res.insert("debit_values".to_string(), Value::Null);
        skip_reconciliation = true;
    }
    if credit_recon_values.is_none() {
        res.insert("credit_values".to_string(), Value::Null);
        skip_reconciliation = true;
    }
    if skip_reconciliation {
        return Ok(res);
    }
    let debit_recon_values = debit_recon_values.expect("checked above");
    let credit_recon_values = credit_recon_values.expect("checked above");

    // recon_debit_amount = debit_recon_values['residual']
    let recon_debit_amount = recon_values_float(&debit_recon_values, "residual")?;
    // recon_credit_amount = -credit_recon_values['residual']
    let recon_credit_amount = -recon_values_float(&credit_recon_values, "residual")?;

    // ==== Match both lines together and compute amounts to reconcile ====
    //
    // Special case for exchange difference lines. In that case, both lines are
    // sharing the same foreign currency but at least one has no amount in
    // foreign currency. In that case, we don't want a rate for the opposite
    // line because the exchange difference is supposed to reduce only the
    // amount in company currency but not the foreign one.
    // exchange_line_mode = recon_currency == company_currency
    //     and debit_currency == credit_currency
    //     and (not debit_available_residual_amounts.get(debit_currency)
    //          or not credit_available_residual_amounts.get(credit_currency))
    let exchange_line_mode = recon_currency == company_currency
        && debit_currency == credit_currency
        && (debit_available.get(&debit_key).is_none() || credit_available.get(&credit_key).is_none());

    // Determine which line is fully matched by the other.
    // compare_amounts = recon_currency.compare_amounts(recon_debit_amount, recon_credit_amount)
    let compare_amounts =
        super::helpers::currency_compare_amounts(&recon_currency, recon_debit_amount, recon_credit_amount).await?;
    // min_recon_amount = min(recon_debit_amount, recon_credit_amount)
    let min_recon_amount = recon_debit_amount.min(recon_credit_amount);
    // debit_fully_matched = compare_amounts <= 0
    let debit_fully_matched = compare_amounts <= 0.0;
    // credit_fully_matched = compare_amounts >= 0
    let credit_fully_matched = compare_amounts >= 0.0;

    // def get_amount_range_after_rate(currency_from, currency_to, amount, rate):
    //     if not rate:
    //         return 0.0, 0.0, 0.0
    //     half_rounding = currency_from.rounding / 2
    //     return (
    //         currency_to.round((amount - half_rounding) * rate),
    //         currency_to.round(amount * rate),
    //         currency_to.round((amount + half_rounding) * rate))
    let get_amount_range_after_rate =
        |currency_from: &Records, currency_to: &Records, amount: f64, rate: f64| {
            let currency_from = currency_from.clone();
            let currency_to = currency_to.clone();
            Box::pin(async move {
                if rate == 0.0 {
                    return Ok::<(f64, f64, f64), OdooError>((0.0, 0.0, 0.0));
                }
                // half_rounding = currency_from.rounding / 2
                let rounding = currency_from.get("rounding").await?.to_f64().unwrap_or(1.0);
                let half_rounding = rounding / 2.0;
                Ok((
                    currency_round(&currency_to, (amount - half_rounding) * rate).await?,
                    currency_round(&currency_to, amount * rate).await?,
                    currency_round(&currency_to, (amount + half_rounding) * rate).await?,
                ))
            })
        };

    // ==== Computation of partial amounts ====
    // (`partial_debit_amount`/`partial_credit_amount` are defined by Python
    // only in the `recon_currency != company_currency` branch and only used
    // under the same condition below; the port carries a neutral default.)
    let debit_rate;
    let credit_rate;
    let partial_amount;
    let mut partial_debit_amount = 0.0;
    let mut partial_credit_amount = 0.0;
    let partial_debit_amount_currency;
    let partial_credit_amount_currency;
    if recon_currency == company_currency {
        // if exchange_line_mode:
        //     debit_rate = None
        //     credit_rate = None
        // else:
        //     debit_rate = debit_available_residual_amounts.get(debit_currency, {}).get('rate')
        //     credit_rate = credit_available_residual_amounts.get(credit_currency, {}).get('rate')
        debit_rate = if exchange_line_mode {
            Value::Null
        } else {
            debit_available
                .get(&debit_key)
                .and_then(|values| values.get("rate"))
                .cloned()
                .unwrap_or(Value::Null)
        };
        credit_rate = if exchange_line_mode {
            Value::Null
        } else {
            credit_available
                .get(&credit_key)
                .and_then(|values| values.get("rate"))
                .cloned()
                .unwrap_or(Value::Null)
        };

        // Compute the partial amount expressed in company currency.
        // partial_amount = min_recon_amount
        partial_amount = min_recon_amount;

        // Compute the partial amount expressed in foreign currency.
        // if debit_rate:
        //     partial_debit_amount_currency = debit_currency.round(debit_rate * min_recon_amount)
        //     partial_debit_amount_currency = min(partial_debit_amount_currency, remaining_debit_amount_curr)
        // else:
        //     partial_debit_amount_currency = 0.0
        if debit_rate.is_truthy() {
            let rounded = currency_round(&debit_currency, debit_rate.to_f64().unwrap_or(0.0) * min_recon_amount).await?;
            partial_debit_amount_currency = rounded.min(remaining_debit_amount_curr);
        } else {
            partial_debit_amount_currency = 0.0;
        }
        // if credit_rate:
        //     partial_credit_amount_currency = credit_currency.round(credit_rate * min_recon_amount)
        //     partial_credit_amount_currency = min(partial_credit_amount_currency, -remaining_credit_amount_curr)
        // else:
        //     partial_credit_amount_currency = 0.0
        if credit_rate.is_truthy() {
            let rounded =
                currency_round(&credit_currency, credit_rate.to_f64().unwrap_or(0.0) * min_recon_amount).await?;
            partial_credit_amount_currency = rounded.min(-remaining_credit_amount_curr);
        } else {
            partial_credit_amount_currency = 0.0;
        }
    } else {
        // recon_currency != company_currency
        // if exchange_line_mode:
        //     debit_rate = None
        //     credit_rate = None
        // else:
        //     debit_rate = debit_recon_values['rate']
        //     credit_rate = credit_recon_values['rate']
        debit_rate = if exchange_line_mode {
            Value::Null
        } else {
            debit_recon_values.get("rate").cloned().unwrap_or(Value::Null)
        };
        credit_rate = if exchange_line_mode {
            Value::Null
        } else {
            credit_recon_values.get("rate").cloned().unwrap_or(Value::Null)
        };

        // Compute the partial amount expressed in foreign currency.
        // partial_debit_amount_range = get_amount_range_after_rate(
        //     currency_from=debit_currency, currency_to=company_currency,
        //     amount=min_recon_amount, rate=(1 / debit_rate) if debit_rate else 0.0)
        let debit_rate_f64 = if debit_rate.is_truthy() { debit_rate.to_f64().unwrap_or(0.0) } else { 0.0 };
        let partial_debit_amount_range = get_amount_range_after_rate(
            &debit_currency,
            &company_currency,
            min_recon_amount,
            if debit_rate.is_truthy() { 1.0 / debit_rate_f64 } else { 0.0 },
        )
        .await?;
        // partial_debit_amount = partial_debit_amount_range[1]
        // partial_debit_amount = min(partial_debit_amount, remaining_debit_amount)
        partial_debit_amount = partial_debit_amount_range.1.min(remaining_debit_amount);
        // partial_credit_amount_range = get_amount_range_after_rate(
        //     currency_from=credit_currency, currency_to=company_currency,
        //     amount=min_recon_amount, rate=(1 / credit_rate) if credit_rate else 0.0)
        let credit_rate_f64 = if credit_rate.is_truthy() { credit_rate.to_f64().unwrap_or(0.0) } else { 0.0 };
        let partial_credit_amount_range = get_amount_range_after_rate(
            &credit_currency,
            &company_currency,
            min_recon_amount,
            if credit_rate.is_truthy() { 1.0 / credit_rate_f64 } else { 0.0 },
        )
        .await?;
        // partial_credit_amount = partial_credit_amount_range[1]
        // partial_credit_amount = min(partial_credit_amount, -remaining_credit_amount)
        partial_credit_amount = partial_credit_amount_range.1.min(-remaining_credit_amount);
        // partial_amount = min(partial_debit_amount, partial_credit_amount)
        let mut partial_amount_value = partial_debit_amount.min(partial_credit_amount);

        // Prevent exchange differences if amounts are close enough to be a
        // rounding issue after applying the exchange rate and then, rounding
        // amounts to store them into the monetary fields.
        // if (company_currency.compare_amounts(partial_debit_amount, partial_credit_amount_range[2]) <= 0
        //     and company_currency.compare_amounts(partial_debit_amount, partial_credit_amount_range[0]) >= 0
        //     and company_currency.compare_amounts(partial_credit_amount, partial_debit_amount_range[2]) <= 0
        //     and company_currency.compare_amounts(partial_credit_amount, partial_debit_amount_range[0]) >= 0):
        //     partial_amount = min(remaining_debit_amount, -remaining_credit_amount)
        //     partial_debit_amount = partial_amount
        //     partial_credit_amount = partial_amount
        let cmp = |a: f64, b: f64| {
            super::helpers::currency_compare_amounts(&company_currency, a, b)
        };
        if cmp(partial_debit_amount, partial_credit_amount_range.2).await? <= 0.0
            && cmp(partial_debit_amount, partial_credit_amount_range.0).await? >= 0.0
            && cmp(partial_credit_amount, partial_debit_amount_range.2).await? <= 0.0
            && cmp(partial_credit_amount, partial_debit_amount_range.0).await? >= 0.0
        {
            partial_amount_value = remaining_debit_amount.min(-remaining_credit_amount);
            partial_debit_amount = partial_amount_value;
            partial_credit_amount = partial_amount_value;
        }
        partial_amount = partial_amount_value;

        // Compute the partial amount expressed in foreign currency.
        // Take care to handle the case when a line expressed in company
        // currency is mimicking the foreign currency of the opposite line.
        // if debit_currency == company_currency:
        //     partial_debit_amount_currency = partial_amount
        // else:
        //     partial_debit_amount_currency = min_recon_amount
        partial_debit_amount_currency = if debit_currency == company_currency {
            partial_amount
        } else {
            min_recon_amount
        };
        // if credit_currency == company_currency:
        //     partial_credit_amount_currency = partial_amount
        // else:
        //     partial_credit_amount_currency = min_recon_amount
        partial_credit_amount_currency = if credit_currency == company_currency {
            partial_amount
        } else {
            min_recon_amount
        }
    }

    // Computation of the partial exchange difference. You can skip this part
    // using the `no_exchange_difference` context key (when reconciling an
    // exchange difference for example).
    // if not self.env.context.get('no_exchange_difference')
    //        and not self.env.context.get('no_exchange_difference_no_recursive'):
    if !no_exchange_difference
        && !recs.env().context().get("no_exchange_difference_no_recursive").is_some_and(Value::is_truthy)
    {
        // exchange_lines_to_fix = self.env['account.move.line']
        let mut exchange_lines_to_fix = recs.model("account.move.line").browse(());
        // amounts_list = []
        let mut amounts_list: Vec<Value> = Vec::new();
        if recon_currency == company_currency {
            // if debit_fully_matched:
            //     debit_exchange_amount = remaining_debit_amount_curr - partial_debit_amount_currency
            //     if not debit_currency.is_zero(debit_exchange_amount):
            //         exchange_lines_to_fix += debit_aml
            //         amounts_list.append({'amount_residual_currency': debit_exchange_amount})
            //         remaining_debit_amount_curr -= debit_exchange_amount
            if debit_fully_matched {
                let debit_exchange_amount = remaining_debit_amount_curr - partial_debit_amount_currency;
                if !currency_is_zero(&debit_currency, debit_exchange_amount).await? {
                    exchange_lines_to_fix = exchange_lines_to_fix.concat_one(&debit_aml)?;
                    amounts_list.push(v!({"amount_residual_currency": debit_exchange_amount}));
                    remaining_debit_amount_curr -= debit_exchange_amount;
                }
            }
            // if credit_fully_matched:
            //     credit_exchange_amount = remaining_credit_amount_curr + partial_credit_amount_currency
            //     if not credit_currency.is_zero(credit_exchange_amount):
            //         exchange_lines_to_fix += credit_aml
            //         amounts_list.append({'amount_residual_currency': credit_exchange_amount})
            //         remaining_credit_amount_curr += credit_exchange_amount
            if credit_fully_matched {
                let credit_exchange_amount = remaining_credit_amount_curr + partial_credit_amount_currency;
                if !currency_is_zero(&credit_currency, credit_exchange_amount).await? {
                    exchange_lines_to_fix = exchange_lines_to_fix.concat_one(&credit_aml)?;
                    amounts_list.push(v!({"amount_residual_currency": credit_exchange_amount}));
                    remaining_credit_amount_curr += credit_exchange_amount;
                }
            }
        } else {
            // if debit_fully_matched:
            //     # Create an exchange difference on the remaining amount
            //     # expressed in company's currency.
            //     debit_exchange_amount = remaining_debit_amount - partial_amount
            //     if not company_currency.is_zero(debit_exchange_amount):
            //         exchange_lines_to_fix += debit_aml
            //         amounts_list.append({'amount_residual': debit_exchange_amount})
            //         remaining_debit_amount -= debit_exchange_amount
            //         if debit_currency == company_currency:
            //             remaining_debit_amount_curr -= debit_exchange_amount
            // else:
            //     # Create an exchange difference ensuring the rate between the
            //     # residual amounts expressed in both foreign and company's
            //     # currency is still consistent regarding the rate between
            //     # 'amount_currency' & 'balance'.
            //     debit_exchange_amount = partial_debit_amount - partial_amount
            //     if company_currency.compare_amounts(debit_exchange_amount, 0.0) > 0:
            //         exchange_lines_to_fix += debit_aml
            //         amounts_list.append({'amount_residual': debit_exchange_amount})
            //         remaining_debit_amount -= debit_exchange_amount
            //         if debit_currency == company_currency:
            //             remaining_debit_amount_curr -= debit_exchange_amount
            if debit_fully_matched {
                let debit_exchange_amount = remaining_debit_amount - partial_amount;
                if !currency_is_zero(&company_currency, debit_exchange_amount).await? {
                    exchange_lines_to_fix = exchange_lines_to_fix.concat_one(&debit_aml)?;
                    amounts_list.push(v!({"amount_residual": debit_exchange_amount}));
                    remaining_debit_amount -= debit_exchange_amount;
                    if debit_currency == company_currency {
                        remaining_debit_amount_curr -= debit_exchange_amount;
                    }
                }
            } else {
                let debit_exchange_amount = partial_debit_amount - partial_amount;
                if super::helpers::currency_compare_amounts(&company_currency, debit_exchange_amount, 0.0).await? > 0.0 {
                    exchange_lines_to_fix = exchange_lines_to_fix.concat_one(&debit_aml)?;
                    amounts_list.push(v!({"amount_residual": debit_exchange_amount}));
                    remaining_debit_amount -= debit_exchange_amount;
                    if debit_currency == company_currency {
                        remaining_debit_amount_curr -= debit_exchange_amount;
                    }
                }
            }

            // if credit_fully_matched:
            //     # Create an exchange difference on the remaining amount
            //     # expressed in company's currency.
            //     credit_exchange_amount = remaining_credit_amount + partial_amount
            //     if not company_currency.is_zero(credit_exchange_amount):
            //         exchange_lines_to_fix += credit_aml
            //         amounts_list.append({'amount_residual': credit_exchange_amount})
            //         remaining_credit_amount -= credit_exchange_amount
            //         if credit_currency == company_currency:
            //             remaining_credit_amount_curr -= credit_exchange_amount
            // else:
            //     # Create an exchange difference ensuring the rate between the
            //     # residual amounts expressed in both foreign and company's
            //     # currency is still consistent regarding the rate between
            //     # 'amount_currency' & 'balance'.
            //     credit_exchange_amount = partial_amount - partial_credit_amount
            //     if company_currency.compare_amounts(credit_exchange_amount, 0.0) < 0:
            //         exchange_lines_to_fix += credit_aml
            //         amounts_list.append({'amount_residual': credit_exchange_amount})
            //         remaining_credit_amount -= credit_exchange_amount
            //         if credit_currency == company_currency:
            //             remaining_credit_amount_curr -= credit_exchange_amount
            if credit_fully_matched {
                let credit_exchange_amount = remaining_credit_amount + partial_amount;
                if !currency_is_zero(&company_currency, credit_exchange_amount).await? {
                    exchange_lines_to_fix = exchange_lines_to_fix.concat_one(&credit_aml)?;
                    amounts_list.push(v!({"amount_residual": credit_exchange_amount}));
                    remaining_credit_amount -= credit_exchange_amount;
                    if credit_currency == company_currency {
                        remaining_credit_amount_curr -= credit_exchange_amount;
                    }
                }
            } else {
                let credit_exchange_amount = partial_amount - partial_credit_amount;
                if super::helpers::currency_compare_amounts(&company_currency, credit_exchange_amount, 0.0).await? < 0.0 {
                    exchange_lines_to_fix = exchange_lines_to_fix.concat_one(&credit_aml)?;
                    amounts_list.push(v!({"amount_residual": credit_exchange_amount}));
                    remaining_credit_amount -= credit_exchange_amount;
                    if credit_currency == company_currency {
                        remaining_credit_amount_curr -= credit_exchange_amount;
                    }
                }
            }
        }

        // if exchange_lines_to_fix:
        if !exchange_lines_to_fix.is_empty() {
            // res['exchange_values'] = exchange_lines_to_fix._prepare_exchange_difference_move_vals(
            //     amounts_list,
            //     exchange_date=max(
            //         debit_aml._get_reconciliation_aml_field_value('date', shadowed_aml_values),
            //         credit_aml._get_reconciliation_aml_field_value('date', shadowed_aml_values)))
            //   `_prepare_exchange_difference_move_vals` (account_move_line.py:3385,
            //   unit account-mdl-account_move_line_3)
            let debit_date = aml_field_value(&debit_aml, "date", shadowed_aml_values).await?;
            let credit_date = aml_field_value(&credit_aml, "date", shadowed_aml_values).await?;
            let exchange_date = max_date(&debit_date, &credit_date)?;
            let exchange_kwargs = vals! {"exchange_date": exchange_date};
            let exchange_values = ret_value(
                exchange_lines_to_fix
                    .call(
                        "_prepare_exchange_difference_move_vals",
                        &[Value::from_vec(amounts_list)],
                        &exchange_kwargs,
                    )
                    .await?,
                "_prepare_exchange_difference_move_vals",
            )?;
            let mut exchange_values = match exchange_values {
                Value::Object(values) => values,
                other => {
                    return Err(OdooError::internal(format!(
                        "_prepare_exchange_difference_move_vals must return a dict, got {}",
                        other.py_repr()
                    )));
                }
            };
            // res['exchange_values']['to_post'] =
            //     debit_aml.parent_state == 'posted' and credit_aml.parent_state == 'posted'
            let to_post = debit_aml.get("parent_state").await? == v!("posted")
                && credit_aml.get("parent_state").await? == v!("posted");
            exchange_values.insert("to_post".to_string(), Value::from(to_post));
            res.insert("exchange_values".to_string(), Value::Object(exchange_values));
        }
    }

    // ==== Create partials ====
    // remaining_debit_amount -= partial_amount
    remaining_debit_amount -= partial_amount;
    // remaining_credit_amount += partial_amount
    remaining_credit_amount += partial_amount;
    // remaining_debit_amount_curr -= partial_debit_amount_currency
    remaining_debit_amount_curr -= partial_debit_amount_currency;
    // remaining_credit_amount_curr += partial_credit_amount_currency
    remaining_credit_amount_curr += partial_credit_amount_currency;

    // res['partial_values'] = {
    //     'amount': partial_amount,
    //     'debit_amount_currency': partial_debit_amount_currency,
    //     'credit_amount_currency': partial_credit_amount_currency,
    //     'debit_move_id': debit_aml.id,
    //     'credit_move_id': credit_aml.id,
    // }
    let mut partial_values = Object::new();
    partial_values.insert("amount".to_string(), Value::from(partial_amount));
    partial_values.insert("debit_amount_currency".to_string(), Value::from(partial_debit_amount_currency));
    partial_values.insert("credit_amount_currency".to_string(), Value::from(partial_credit_amount_currency));
    partial_values.insert(
        "debit_move_id".to_string(),
        match debit_aml.ids().first() {
            Some(Id::Db(id)) => Value::Int(*id),
            Some(id) => id.to_value(),
            None => Value::Bool(false),
        },
    );
    partial_values.insert(
        "credit_move_id".to_string(),
        match credit_aml.ids().first() {
            Some(Id::Db(id)) => Value::Int(*id),
            Some(id) => id.to_value(),
            None => Value::Bool(false),
        },
    );
    res.insert("partial_values".to_string(), Value::Object(partial_values));
    // res['debit_aml'] = debit_aml
    res.insert("debit_aml".to_string(), super::helpers::ids_value(&debit_aml));
    // res['credit_aml'] = credit_aml
    res.insert("credit_aml".to_string(), super::helpers::ids_value(&credit_aml));

    // debit_values['amount_residual'] = remaining_debit_amount
    // debit_values['amount_residual_currency'] = remaining_debit_amount_curr
    // credit_values['amount_residual'] = remaining_credit_amount
    // credit_values['amount_residual_currency'] = remaining_credit_amount_curr
    // (the Python mutates the caller's dicts; the port carries the updated
    // dicts back through `res`)
    debit_values.insert("amount_residual".to_string(), Value::from(remaining_debit_amount));
    debit_values
        .insert("amount_residual_currency".to_string(), Value::from(remaining_debit_amount_curr));
    credit_values.insert("amount_residual".to_string(), Value::from(remaining_credit_amount));
    credit_values
        .insert("amount_residual_currency".to_string(), Value::from(remaining_credit_amount_curr));
    res.insert("debit_values".to_string(), Value::Object(debit_values));
    res.insert("credit_values".to_string(), Value::Object(credit_values));

    // if (debit_currency.is_zero(debit_values['amount_residual_currency'])
    //        and company_currency.is_zero(debit_values['amount_residual'])):
    //     res['debit_values'] = None
    if currency_is_zero(&debit_currency, remaining_debit_amount_curr).await?
        && currency_is_zero(&company_currency, remaining_debit_amount).await?
    {
        res.insert("debit_values".to_string(), Value::Null);
    }
    // if (credit_currency.is_zero(credit_values['amount_residual_currency'])
    //        and company_currency.is_zero(credit_values['amount_residual'])):
    //     res['credit_values'] = None
    if currency_is_zero(&credit_currency, remaining_credit_amount_curr).await?
        && currency_is_zero(&company_currency, remaining_credit_amount).await?
    {
        res.insert("credit_values".to_string(), Value::Null);
    }
    Ok(res)
}

/// The float of a residual-amounts entry (`values['residual']` and friends).
fn recon_values_float(values: &Value, key: &str) -> OdooResult<f64> {
    values
        .as_object()
        .and_then(|values| values.get(key))
        .and_then(Value::to_f64)
        .ok_or_else(|| OdooError::internal(format!("KeyError: {key:?} (in the residual amounts)")))
}

/// `max(date, date)` of the two reconciliation dates (Python compares dates;
/// a falsy date would raise a `TypeError` there, the port the same internal
/// error).
fn max_date(left: &Value, right: &Value) -> OdooResult<Value> {
    let to_date = |value: &Value| -> OdooResult<chrono::NaiveDate> {
        match value {
            Value::Date(date) => Ok(*date),
            other => Err(OdooError::internal(format!(
                "'<' not supported between instances of 'datetime.date' and {} (in the exchange date)",
                other.py_repr()
            ))),
        }
    };
    let left = to_date(left)?;
    let right = to_date(right)?;
    Ok(Value::Date(left.max(right)))
}
