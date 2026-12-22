//! The taxes-computation plumbing of `AccountMove`
//! (`odoo/addons/account/models/account_move.py` lines 1678-1996): the
//! `_prepare_*_for_taxes_computation` family, the extraction of the rounded
//! base/tax lines, the `tax_totals` compute and the payment-term details.
//!
//! The record arguments travel through the dynamic calls as ids (contract
//! §14; see `helpers::ids_value` — new ids use the `__new_id__` object shape,
//! so the lines of an unsaved move keep working).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_tools::float_utils::float_compare;

use super::helpers::{
    call_value, format_date_env, ids_of_value, ids_value, is_invoice, is_inbound, is_refund,
    origin_db_id,
};

/// `account.tax._prepare_base_line_for_taxes_computation(record, **kwargs)`
/// (account_tax.py:1596, unit account-mdl-account_tax_*): the dynamic dispatch
/// shared by the `_prepare_*` methods below.
async fn prepare_base_line(mv: &Records, record: Value, kwargs: Object) -> OdooResult<Value> {
    let ret = mv
        .model("account.tax")
        .call("_prepare_base_line_for_taxes_computation", &[record], &kwargs)
        .await?;
    Ok(call_value(ret))
}

method! {
    /// `_get_product_base_line_currency_rate(self, product_line)`
    /// (account_move.py:1678).
    pub async fn _get_product_base_line_currency_rate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let product_line = p.get("product_line", Value::Null)?;
        p.done()?;
        if is_invoice(recs, true).await? {
            return Ok(Ret::Value(recs.get("invoice_currency_rate").await?));
        }
        let product_line = recs.model("account.move.line").browse(ids_of_value(&product_line));
        let amount_currency = product_line.get("amount_currency").await?.to_f64().unwrap_or(0.0);
        let balance = product_line.get("balance").await?.to_f64().unwrap_or(0.0);
        let rate = if balance != 0.0 { (amount_currency / balance).abs() } else { 0.0 };
        Ok(Ret::Value(Value::from(rate)))
    }
}

method! {
    /// `_prepare_product_base_line_for_taxes_computation(self, product_line)`
    /// (account_move.py:1683): convert an account.move.line having
    /// display_type='product' into a base line for the taxes computation.
    ///
    /// :param product_line: An account.move.line.
    /// :return: A base line returned by '_prepare_base_line_for_taxes_computation'.
    pub async fn _prepare_product_base_line_for_taxes_computation(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let product_line_value = p.get("product_line", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        let product_line = recs.model("account.move.line").browse(ids_of_value(&product_line_value));
        let is_inv = is_invoice(recs, true).await?;
        let sign = if is_inv { recs.get("direction_sign").await? } else { Value::from(1) };

        let mut call_kwargs = Object::new();
        // `price_unit: product_line.price_unit if is_invoice else amount_currency`
        call_kwargs.insert(
            "price_unit".to_string(),
            if is_inv {
                product_line.get("price_unit").await?
            } else {
                product_line.get("amount_currency").await?
            },
        );
        call_kwargs.insert(
            "quantity".to_string(),
            if is_inv {
                product_line.get("quantity").await?
            } else {
                Value::from(1.0)
            },
        );
        call_kwargs.insert(
            "discount".to_string(),
            if is_inv {
                product_line.get("discount").await?
            } else {
                Value::from(0.0)
            },
        );
        let rate = call_value(
            recs.call("_get_product_base_line_currency_rate", &[product_line_value.clone()], &Object::new())
                .await?,
        );
        call_kwargs.insert("rate".to_string(), rate);
        call_kwargs.insert("sign".to_string(), sign);
        call_kwargs.insert(
            "special_mode".to_string(),
            if is_inv { Value::Bool(false) } else { v!("total_excluded") },
        );
        call_kwargs.insert("name".to_string(), product_line.get("name").await?);

        // `computation_key = (product_line.extra_tax_data or {}).get('computation_key', '')`
        let extra_tax_data = product_line.get("extra_tax_data").await?;
        let computation_key = extra_tax_data
            .as_object()
            .and_then(|data| data.get("computation_key"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if computation_key.starts_with("global_discount") {
            call_kwargs.insert("special_type".to_string(), v!("global_discount"));
        } else if computation_key.starts_with("down_payment") {
            call_kwargs.insert("special_type".to_string(), v!("down_payment"));
        }

        let base_line = prepare_base_line(recs, product_line_value, call_kwargs).await?;
        Ok(Ret::Value(base_line))
    }
}

method! {
    /// `_prepare_epd_base_line_for_taxes_computation(self, epd_line)`
    /// (account_move.py:1711): convert an account.move.line having
    /// display_type='epd' into a base line for the taxes computation.
    ///
    /// :param epd_line: An account.move.line.
    /// :return: A base line returned by '_prepare_base_line_for_taxes_computation'.
    pub async fn _prepare_epd_base_line_for_taxes_computation(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let epd_line_value = p.get("epd_line", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        let epd_line = recs.model("account.move.line").browse(ids_of_value(&epd_line_value));
        let sign = recs.get("direction_sign").await?;
        let rate = recs.get("invoice_currency_rate").await?;
        let sign_f64 = sign.to_f64().unwrap_or(0.0);
        let amount_currency = epd_line.get("amount_currency").await?.to_f64().unwrap_or(0.0);

        let mut call_kwargs = Object::new();
        call_kwargs.insert("price_unit".to_string(), Value::from(sign_f64 * amount_currency));
        call_kwargs.insert("quantity".to_string(), Value::from(1.0));
        call_kwargs.insert("sign".to_string(), sign);
        call_kwargs.insert("special_mode".to_string(), v!("total_excluded"));
        call_kwargs.insert("special_type".to_string(), v!("early_payment"));
        call_kwargs.insert("is_refund".to_string(), Value::from(is_refund(recs).await?));
        call_kwargs.insert("rate".to_string(), rate);

        let base_line = prepare_base_line(recs, epd_line_value, call_kwargs).await?;
        Ok(Ret::Value(base_line))
    }
}

method! {
    /// `_prepare_epd_base_lines_for_taxes_computation_from_base_lines(self, base_lines)`
    /// (account_move.py:1733): anticipate the epd lines to be generated from
    /// the base lines passed as parameter. When the record is in draft (not
    /// saved), the accounting items are not there so we can't call
    /// '_prepare_epd_base_line_for_taxes_computation'.
    ///
    /// :param base_lines: The base lines generated by
    ///                    '_prepare_product_base_line_for_taxes_computation'.
    ///                    Python passes the `account.move.line` recordset the
    ///                    product base lines were prepared from
    ///                    (`base_amls`, account_move.py:1912) and reads
    ///                    `base_lines.mapped('epd_needed')`.
    /// :return: A list of base lines representing the epd lines.
    pub async fn _prepare_epd_base_lines_for_taxes_computation_from_base_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let base_lines_value = p.get("base_lines", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        let base_amls = recs.model("account.move.line").browse(ids_of_value(&base_lines_value));
        // `base_lines.mapped('epd_needed')`: the Json field holds
        // `list(epd_needed.items())` (account_move_line.py:1589)
        let epd_needed_values = base_amls.mapped("epd_needed").await?;

        // `_sync_dynamic_line_needed_values` (account_move.py:3356, unit
        // account-mdl-account_move_4) returns `{grouping_key: values}`; the
        // port carries the dict with dict keys as a list of
        // `[grouping_key, values]` pairs, the shape `needed_terms` uses.
        let aggregated_results = call_value(
            recs.call("_sync_dynamic_line_needed_values", &[Value::from_vec(epd_needed_values)], &Object::new())
                .await?,
        );
        let sign = recs.get("direction_sign").await?;
        let rate = recs.get("invoice_currency_rate").await?;
        let sign_f64 = sign.to_f64().unwrap_or(0.0);
        let currency_id = ids_value(&recs.recs("currency_id").await?);
        let partner_id = ids_value(&recs.recs("commercial_partner_id").await?);

        let mut epd_lines: Vec<Value> = Vec::new();
        for pair in aggregated_results.as_slice().unwrap_or(&[]).iter() {
            let Value::Tuple(pair) = pair else {
                return Err(OdooError::internal(
                    "_sync_dynamic_line_needed_values() must return [grouping_key, values] pairs",
                ));
            };
            let grouping_key = pair.first().cloned().unwrap_or(Value::Null);
            let values = pair.get(1).cloned().unwrap_or(Value::Null);
            let Value::Object(grouping_key) = &grouping_key else {
                return Err(OdooError::internal("the grouping key must be a dict"));
            };
            let Value::Object(values) = &values else {
                return Err(OdooError::internal("the grouped values must be a dict"));
            };
            // `all_values = {**grouping_key, **values}`
            let mut all_values = grouping_key.clone();
            for (key, value) in values {
                all_values.insert(key.clone(), value.clone());
            }
            // `tax_ids=self.env['account.tax'].browse(all_values['tax_ids'][0][2])`
            let tax_ids_commands = all_values
                .get("tax_ids")
                .and_then(Value::as_slice)
                .and_then(|commands| commands.first())
                .and_then(|command| command.as_slice())
                .and_then(|parts| parts.get(2))
                .cloned()
                .ok_or_else(|| OdooError::internal("KeyError: all_values['tax_ids'][0][2]"))?;
            let tax_ids = recs.model("account.tax").browse(ids_of_value(&tax_ids_commands));
            // `account_id=self.env['account.account'].browse(all_values['account_id'])`
            let account_id_value = all_values
                .get("account_id")
                .cloned()
                .ok_or_else(|| OdooError::internal("KeyError: all_values['account_id']"))?;
            let amount_currency = values
                .get("amount_currency")
                .and_then(Value::to_f64)
                .unwrap_or(0.0);

            let mut call_kwargs = Object::new();
            call_kwargs.insert("id".to_string(), Value::Object(grouping_key.clone()));
            call_kwargs.insert("tax_ids".to_string(), ids_value(&tax_ids));
            call_kwargs.insert("price_unit".to_string(), Value::from(sign_f64 * amount_currency));
            call_kwargs.insert("quantity".to_string(), Value::from(1.0));
            call_kwargs.insert("currency_id".to_string(), currency_id.clone());
            call_kwargs.insert("sign".to_string(), Value::from(1));
            call_kwargs.insert("special_mode".to_string(), v!("total_excluded"));
            call_kwargs.insert("special_type".to_string(), v!("early_payment"));
            call_kwargs.insert("partner_id".to_string(), partner_id.clone());
            call_kwargs.insert(
                "account_id".to_string(),
                ids_value(&recs.model("account.account").browse(ids_of_value(&account_id_value))),
            );
            call_kwargs.insert("is_refund".to_string(), Value::from(is_refund(recs).await?));
            call_kwargs.insert("rate".to_string(), rate.clone());

            epd_lines.push(prepare_base_line(recs, Value::Object(all_values), call_kwargs).await?);
        }
        Ok(Ret::Value(Value::Array(epd_lines)))
    }
}

method! {
    /// `_prepare_cash_rounding_base_line_for_taxes_computation(self, cash_rounding_line)`
    /// (account_move.py:1766): convert an account.move.line having
    /// display_type='rounding' into a base line for the taxes computation.
    ///
    /// :param cash_rounding_line: An account.move.line.
    /// :return: A base line returned by '_prepare_base_line_for_taxes_computation'.
    pub async fn _prepare_cash_rounding_base_line_for_taxes_computation(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let cash_rounding_line_value = p.get("cash_rounding_line", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        let cash_rounding_line = recs.model("account.move.line").browse(ids_of_value(&cash_rounding_line_value));
        let sign = recs.get("direction_sign").await?;
        let rate = recs.get("invoice_currency_rate").await?;
        let sign_f64 = sign.to_f64().unwrap_or(0.0);
        let amount_currency = cash_rounding_line.get("amount_currency").await?.to_f64().unwrap_or(0.0);

        let mut call_kwargs = Object::new();
        call_kwargs.insert("price_unit".to_string(), Value::from(sign_f64 * amount_currency));
        call_kwargs.insert("quantity".to_string(), Value::from(1.0));
        call_kwargs.insert("sign".to_string(), sign);
        call_kwargs.insert("special_mode".to_string(), v!("total_excluded"));
        call_kwargs.insert("special_type".to_string(), v!("cash_rounding"));
        call_kwargs.insert("is_refund".to_string(), Value::from(is_refund(recs).await?));
        call_kwargs.insert("rate".to_string(), rate);

        let base_line = prepare_base_line(recs, cash_rounding_line_value, call_kwargs).await?;
        Ok(Ret::Value(base_line))
    }
}

method! {
    /// `_prepare_tax_line_for_taxes_computation(self, tax_line)`
    /// (account_move.py:1788): convert an account.move.line having
    /// display_type='tax' into a tax line for the taxes computation.
    ///
    /// :param tax_line: An account.move.line.
    /// :return: A tax line returned by '_prepare_tax_line_for_taxes_computation'.
    pub async fn _prepare_tax_line_for_taxes_computation(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let tax_line_value = p.get("tax_line", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        let mut call_kwargs = Object::new();
        call_kwargs.insert("sign".to_string(), recs.get("direction_sign").await?);
        let ret = recs
            .model("account.tax")
            .call("_prepare_tax_line_for_taxes_computation", &[tax_line_value], &call_kwargs)
            .await?;
        Ok(Ret::Value(call_value(ret)))
    }
}

method! {
    /// `_prepare_non_deductible_base_line_for_taxes_computation(self, non_deductible_line)`
    /// (account_move.py:1800): convert an account.move.line having
    /// display_type='non_deductible' into a base line for the taxes computation.
    ///
    /// :param non_deductible_line: An account.move.line.
    /// :return: A base line returned by '_prepare_base_line_for_taxes_computation'.
    pub async fn _prepare_non_deductible_base_line_for_taxes_computation(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let non_deductible_line_value = p.get("non_deductible_line", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        let non_deductible_line = recs.model("account.move.line").browse(ids_of_value(&non_deductible_line_value));
        let sign = recs.get("direction_sign").await?;
        let rate = recs.get("invoice_currency_rate").await?;
        let sign_f64 = sign.to_f64().unwrap_or(0.0);
        let amount_currency = non_deductible_line.get("amount_currency").await?.to_f64().unwrap_or(0.0);

        let mut call_kwargs = Object::new();
        call_kwargs.insert("price_unit".to_string(), Value::from(sign_f64 * amount_currency));
        call_kwargs.insert("quantity".to_string(), Value::from(1.0));
        call_kwargs.insert("sign".to_string(), sign);
        call_kwargs.insert("special_mode".to_string(), v!("total_excluded"));
        call_kwargs.insert("special_type".to_string(), v!("non_deductible"));
        call_kwargs.insert("is_refund".to_string(), Value::from(is_refund(recs).await?));
        call_kwargs.insert("rate".to_string(), rate);

        let base_line = prepare_base_line(recs, non_deductible_line_value, call_kwargs).await?;
        Ok(Ret::Value(base_line))
    }
}

method! {
    /// `_prepare_non_deductible_base_lines_for_taxes_computation_from_base_lines(self, base_lines)`
    /// (account_move.py:1821): anticipate the non deductible lines to be
    /// generated from the base lines passed as parameter. When the record is
    /// in draft (not saved), the accounting items are not there so we can't
    /// call '_prepare_non_deductible_base_line_for_taxes_computation'.
    ///
    /// :param base_lines: The base lines generated by
    ///                    '_prepare_product_base_line_for_taxes_computation'.
    ///                    Python passes the `account.move.line` recordset the
    ///                    product base lines were prepared from
    ///                    (`base_amls`, account_move.py:1913) and filters it on
    ///                    the line fields.
    /// :return: A list of base lines representing the non deductible lines.
    pub async fn _prepare_non_deductible_base_lines_for_taxes_computation_from_base_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let base_lines_value = p.get("base_lines", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        let base_amls = recs.model("account.move.line").browse(ids_of_value(&base_lines_value));
        let non_deductible_product_lines = base_amls
            .filtered(|line| {
                Box::pin(async move {
                    let display_type = line.get("display_type").await?;
                    let deductible_percentage = line.get("deductible_percentage").await?.to_f64().unwrap_or(1.0);
                    Ok(display_type == v!("product")
                        && float_compare(deductible_percentage, 1.0, Some(4), None)? != 0)
                })
            })
            .await?;
        if non_deductible_product_lines.is_empty() {
            return Ok(Ret::Value(Value::Array(Vec::new())));
        }

        let sign = recs.get("direction_sign").await?;
        let rate = recs.get("invoice_currency_rate").await?;
        let sign_f64 = sign.to_f64().unwrap_or(0.0);
        let currency_id = ids_value(&recs.recs("currency_id").await?);

        let mut non_deductible_lines: Vec<Value> = Vec::new();
        let mut non_deductible_lines_base_total_currency = 0.0;
        for line in non_deductible_product_lines.iter() {
            let deductible_percentage = line.get("deductible_percentage").await?.to_f64().unwrap_or(1.0);
            let percentage = 1.0 - deductible_percentage;
            let price_subtotal = line.get("price_subtotal").await?.to_f64().unwrap_or(0.0);
            // `line.currency_id.round(sign * line.price_subtotal * percentage)`
            let line_currency = line.recs("currency_id").await?;
            let non_deductible_base_currency = call_value(
                line_currency
                    .call("round", &[Value::from(sign_f64 * price_subtotal * percentage)], &Object::new())
                    .await?,
            )
            .to_f64()
            .unwrap_or(0.0);
            non_deductible_lines_base_total_currency += non_deductible_base_currency;

            // `tax_ids=line.tax_ids.filtered(lambda tax: tax.amount_type != 'fixed')`
            let tax_ids = line
                .recs("tax_ids")
                .await?
                .filtered(|tax| {
                    Box::pin(async move { Ok(tax.get("amount_type").await? != v!("fixed")) })
                })
                .await?;
            let mut call_kwargs = Object::new();
            call_kwargs.insert("price_unit".to_string(), Value::from(-non_deductible_base_currency));
            call_kwargs.insert("quantity".to_string(), Value::from(1.0));
            call_kwargs.insert("sign".to_string(), Value::from(1));
            call_kwargs.insert("special_mode".to_string(), v!("total_excluded"));
            call_kwargs.insert("special_type".to_string(), v!("non_deductible"));
            call_kwargs.insert("tax_ids".to_string(), ids_value(&tax_ids));
            call_kwargs.insert("currency_id".to_string(), currency_id.clone());
            call_kwargs.insert("rate".to_string(), rate.clone());
            non_deductible_lines.push(prepare_base_line(recs, Value::Null, call_kwargs).await?);
        }
        let mut call_kwargs = Object::new();
        call_kwargs.insert(
            "price_unit".to_string(),
            Value::from(non_deductible_lines_base_total_currency),
        );
        call_kwargs.insert("quantity".to_string(), Value::from(1.0));
        call_kwargs.insert("sign".to_string(), Value::from(1));
        call_kwargs.insert("special_mode".to_string(), v!("total_excluded"));
        call_kwargs.insert("special_type".to_string(), Value::Bool(false));
        call_kwargs.insert("currency_id".to_string(), currency_id);
        call_kwargs.insert("rate".to_string(), rate);
        non_deductible_lines.push(prepare_base_line(recs, Value::Null, call_kwargs).await?);
        Ok(Ret::Value(Value::Array(non_deductible_lines)))
    }
}

method! {
    /// `_get_rounded_base_and_tax_lines(self, round_from_tax_lines=True)`
    /// (account_move.py:1871): small helper to extract the base and tax lines
    /// for the taxes computation from the current move. The move could be
    /// stored or not and could have some features generating extra journal
    /// items acting as base lines for the taxes computation (e.g. epd,
    /// rounding lines).
    ///
    /// :param round_from_tax_lines: Indicate if the manual tax amounts of tax
    ///                              journal items should be kept or not. It
    ///                              only works when the move is stored.
    /// :return:                     A tuple <base_lines, tax_lines> for the
    ///                              taxes computation.
    pub async fn _get_rounded_base_and_tax_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let round_from_tax_lines = p.get("round_from_tax_lines", Value::Bool(true))?;
        p.done()?;
        recs.ensure_one()?;
        let is_inv = is_invoice(recs, true).await?;
        // `self.id` — truthy only for a stored record
        let has_id = !recs.is_empty() && recs.id()?.is_truthy();

        let product_lines = if has_id || !is_inv {
            recs.recs("line_ids").await?
        } else {
            recs.recs("invoice_line_ids").await?
        };
        let base_amls = product_lines
            .filtered(|line| {
                Box::pin(async move { Ok(line.get("display_type").await? == v!("product")) })
            })
            .await?;
        let mut base_lines: Vec<Value> = Vec::with_capacity(base_amls.len());
        for line in base_amls.iter() {
            base_lines.push(call_value(
                recs.call(
                    "_prepare_product_base_line_for_taxes_computation",
                    &[ids_value(&line)],
                    &Object::new(),
                )
                .await?,
            ));
        }

        let mut tax_lines: Vec<Value> = Vec::new();
        if has_id {
            // The move is stored so we can add the early payment discount lines directly to reduce the
            // tax amount without touching the untaxed amount.
            let epd_amls = recs
                .recs("line_ids")
                .await?
                .filtered(|line| {
                    Box::pin(async move { Ok(line.get("display_type").await? == v!("epd")) })
                })
                .await?;
            for line in epd_amls.iter() {
                base_lines.push(call_value(
                    recs.call(
                        "_prepare_epd_base_line_for_taxes_computation",
                        &[ids_value(&line)],
                        &Object::new(),
                    )
                    .await?,
                ));
            }
            let cash_rounding_amls = recs
                .recs("line_ids")
                .await?
                .filtered(|line| {
                    Box::pin(async move {
                        Ok(line.get("display_type").await? == v!("rounding")
                            && !line.get("tax_repartition_line_id").await?.is_truthy())
                    })
                })
                .await?;
            for line in cash_rounding_amls.iter() {
                base_lines.push(call_value(
                    recs.call(
                        "_prepare_cash_rounding_base_line_for_taxes_computation",
                        &[ids_value(&line)],
                        &Object::new(),
                    )
                    .await?,
                ));
            }
            let non_deductible_base_lines = recs
                .recs("line_ids")
                .await?
                .filtered(|line| {
                    Box::pin(async move {
                        let display_type = line.get("display_type").await?.to_string();
                        Ok(display_type == "non_deductible_product"
                            || display_type == "non_deductible_product_total")
                    })
                })
                .await?;
            for line in non_deductible_base_lines.iter() {
                base_lines.push(call_value(
                    recs.call(
                        "_prepare_non_deductible_base_line_for_taxes_computation",
                        &[ids_value(&line)],
                        &Object::new(),
                    )
                    .await?,
                ));
            }
            let company_id = ids_value(&recs.recs("company_id").await?);
            recs.model("account.tax")
                .call(
                    "_add_tax_details_in_base_lines",
                    &[Value::Array(base_lines.clone()), company_id.clone()],
                    &Object::new(),
                )
                .await?;
            let tax_amls = recs.recs("line_ids").await?.filtered_field("tax_repartition_line_id").await?;
            for line in tax_amls.iter() {
                tax_lines.push(call_value(
                    recs.call(
                        "_prepare_tax_line_for_taxes_computation",
                        &[ids_value(&line)],
                        &Object::new(),
                    )
                    .await?,
                ));
            }
            if round_from_tax_lines == v!("reapply_currency_rate") {
                for tax_line in tax_lines.iter_mut() {
                    let rate = recs.get("invoice_currency_rate").await?.to_f64().unwrap_or(0.0);
                    if rate != 0.0 {
                        let amount_currency = tax_line
                            .as_object()
                            .and_then(|line| line.get("amount_currency"))
                            .and_then(Value::to_f64)
                            .unwrap_or(0.0);
                        // `self.company_currency_id.round(amount_currency / rate)`
                        let company_currency = recs.recs("company_currency_id").await?;
                        let rounded = call_value(
                            company_currency
                                .call(
                                    "round",
                                    &[Value::from(amount_currency / rate)],
                                    &Object::new(),
                                )
                                .await?,
                        );
                        if let Some(line) = tax_line.as_object_mut() {
                            line.insert("balance".to_string(), rounded);
                        }
                    }
                }
            }
            // `_round_base_lines_tax_details(base_lines, company_id,
            //  tax_lines=tax_lines if round_from_tax_lines else [])`
            let mut round_kwargs = Object::new();
            round_kwargs.insert(
                "tax_lines".to_string(),
                if round_from_tax_lines.is_truthy() {
                    Value::Array(tax_lines.clone())
                } else {
                    Value::Array(Vec::new())
                },
            );
            recs.model("account.tax")
                .call(
                    "_round_base_lines_tax_details",
                    &[Value::Array(base_lines.clone()), company_id],
                    &round_kwargs,
                )
                .await?;
        } else {
            // The move is not stored yet so the only thing we have is the invoice lines.
            let epd_lines = call_value(
                recs.call(
                    "_prepare_epd_base_lines_for_taxes_computation_from_base_lines",
                    &[ids_value(&base_amls)],
                    &Object::new(),
                )
                .await?,
            );
            base_lines.extend(epd_lines.as_slice().unwrap_or(&[]).iter().cloned());
            let non_deductible_lines = call_value(
                recs.call(
                    "_prepare_non_deductible_base_lines_for_taxes_computation_from_base_lines",
                    &[ids_value(&base_amls)],
                    &Object::new(),
                )
                .await?,
            );
            base_lines.extend(non_deductible_lines.as_slice().unwrap_or(&[]).iter().cloned());
            let company_id = ids_value(&recs.recs("company_id").await?);
            recs.model("account.tax")
                .call(
                    "_add_tax_details_in_base_lines",
                    &[Value::Array(base_lines.clone()), company_id.clone()],
                    &Object::new(),
                )
                .await?;
            recs.model("account.tax")
                .call(
                    "_round_base_lines_tax_details",
                    &[Value::Array(base_lines.clone()), company_id],
                    &Object::new(),
                )
                .await?;
        }

        // todo: modify the _order in master
        // `base_lines[:len(base_amls)] = sorted(base_lines[:len(base_amls)],
        //  key=lambda base_line: (base_line['record'].sequence,
        //                         base_line['record']._origin.id))`
        let base_count = base_amls.len();
        let mut keys: Vec<(f64, i64)> = Vec::with_capacity(base_count);
        for base_line in base_lines.iter().take(base_count) {
            let record = base_line
                .as_object()
                .and_then(|line| line.get("record"))
                .ok_or_else(|| OdooError::internal("KeyError: base_line['record']"))?;
            let line = recs.model("account.move.line").browse(ids_of_value(record));
            let sequence = line.get("sequence").await?.to_f64().unwrap_or(0.0);
            let origin_id = origin_db_id(&line).ok_or_else(|| {
                // Python: sorting with `None` in the keys raises `TypeError`
                OdooError::internal("TypeError: '<' not supported between NoneType and int (the sort key `record._origin.id`)")
            })?;
            keys.push((sequence, origin_id));
        }
        let mut order: Vec<usize> = (0..base_count).collect();
        order.sort_by(|a, b| {
            keys[*a]
                .0
                .partial_cmp(&keys[*b].0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(keys[*a].1.cmp(&keys[*b].1))
        });
        let mut sorted_base_lines: Vec<Value> = Vec::with_capacity(base_lines.len());
        for index in &order {
            sorted_base_lines.push(base_lines[*index].clone());
        }
        sorted_base_lines.extend(base_lines.into_iter().skip(base_count));
        Ok(Ret::Value(Value::Tuple(vec![
            Value::Array(sorted_base_lines),
            Value::Array(tax_lines),
        ])))
    }
}

method! {
    /// `_compute_tax_totals(self)` (account_move.py:1936),
    /// `@api.depends_context('lang')` and
    /// `@api.depends('invoice_line_ids.currency_rate', ..., 'line_ids.tax_repartition_line_id')`:
    /// computed field used for custom widget's rendering. Only set on
    /// invoices.
    pub async fn _compute_tax_totals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for mv in recs.iter() {
            if is_invoice(&mv, true).await? {
                // `base_lines, _tax_lines = move._get_rounded_base_and_tax_lines()`
                let rounded = call_value(
                    mv.call("_get_rounded_base_and_tax_lines", &[], &Object::new()).await?,
                );
                let base_lines = rounded.idx(0).cloned().unwrap_or(Value::Array(Vec::new()));
                let mut tax_totals = call_value(
                    mv.model("account.tax")
                        .call(
                            "_get_tax_totals_summary",
                          &[],
                            &vals! {
                                "base_lines": base_lines,
                                "currency": ids_value(&mv.recs("currency_id").await?),
                                "company": ids_value(&mv.recs("company_id").await?),
                                "cash_rounding": ids_value(&mv.sudo(true).recs("invoice_cash_rounding_id").await?),
                            },
                        )
                        .await?,
                );
                let Value::Object(tax_totals) = &mut tax_totals else {
                    return Err(OdooError::internal(
                        "_get_tax_totals_summary() must return a dict",
                    ));
                };
                // `if any(line.display_type == 'rounding' and
                //         line.tax_repartition_line_id for line in move.line_ids)`
                let mut has_rounding_tax_line = false;
                for line in mv.recs("line_ids").await?.iter() {
                    if line.get("display_type").await? == v!("rounding")
                        && line.get("tax_repartition_line_id").await?.is_truthy()
                    {
                        has_rounding_tax_line = true;
                        break;
                    }
                }
                if has_rounding_tax_line {
                    tax_totals.insert("has_biggest_tax_cash_rounding".to_string(), Value::Bool(true));
                }
                // `move.company_id.display_invoice_tax_company_currency and
                //  move.company_currency_id != move.currency_id and
                //  tax_totals['has_tax_groups'] and
                //  move.is_sale_document(include_receipts=True)`
                let has_tax_groups = tax_totals
                    .get("has_tax_groups")
                    .map(Value::is_truthy)
                    .ok_or_else(|| OdooError::internal("KeyError: tax_totals['has_tax_groups']"))?;
                let display_in_company_currency = mv.recs("company_id").await?.get("display_invoice_tax_company_currency").await?.is_truthy()
                    && mv.recs("company_currency_id").await? != mv.recs("currency_id").await?
                    && has_tax_groups
                    && super::helpers::is_sale_document(&mv, true).await?;
                tax_totals.insert(
                    "display_in_company_currency".to_string(),
                    Value::from(display_in_company_currency),
                );
                mv.set("tax_totals", Value::Object(tax_totals.clone())).await?;
            } else {
                // Non-invoice moves don't support that field (because of multicurrency: all lines of the invoice share the same currency)
                mv.set("tax_totals", Value::Null).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_payment_term_details(self)` (account_move.py:1966),
    /// `@api.depends('show_payment_term_details')`: returns an [] containing
    /// the payment term's information to be displayed on the invoice's PDF.
    pub async fn _compute_payment_term_details(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for invoice in recs.iter() {
            invoice.set("payment_term_details", Value::Bool(false)).await?;
            if invoice.get("show_payment_term_details").await?.is_truthy() {
                let sign = if is_inbound(&invoice, true).await? { 1.0 } else { -1.0 };
                let mut payment_term_details: Vec<Value> = Vec::new();
                let term_lines = invoice
                    .recs("line_ids")
                    .await?
                    .filtered(|line| {
                        Box::pin(async move { Ok(line.get("display_type").await? == v!("payment_term")) })
                    })
                    .await?
                    .sorted(Some("date_maturity"), false)
                    .await?;
                for line in term_lines.iter() {
                    let date_maturity = line.get("date_maturity").await?;
                    let mut detail = Object::new();
                    detail.insert(
                        "date".to_string(),
                        Value::from(format_date_env(recs, &date_maturity).await?),
                    );
                    let amount_currency = line.get("amount_currency").await?.to_f64().unwrap_or(0.0);
                    detail.insert("amount".to_string(), Value::from(sign * amount_currency));
                    payment_term_details.push(Value::Object(detail));
                }
                invoice.set("payment_term_details", Value::Array(payment_term_details)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_show_payment_term_details(self)` (account_move.py:1983),
    /// `@api.depends('move_type', 'payment_state', 'invoice_payment_term_id')`:
    /// determines whether or not an additional table should be added at the
    /// end of the invoice to display the various terms, and whether or not
    /// there is an early pay discount in this invoice that should be
    /// displayed.
    pub async fn _compute_show_payment_term_details(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let move_types = call_value(
            recs.call("_early_payment_discount_move_types", &[], &Object::new()).await?,
        );
        for invoice in recs.iter() {
            let move_type = invoice.get("move_type").await?;
            let in_move_types = move_types
                .as_slice()
                .map(|types| types.iter().any(|entry| entry == &move_type))
                .unwrap_or(false);
            let payment_state = invoice.get("payment_state").await?.to_string();
            let in_not_paid_or_partial = payment_state == "not_paid" || payment_state == "partial";
            if in_move_types && in_not_paid_or_partial {
                let payment_term_lines = invoice
                    .recs("line_ids")
                    .await?
                    .filtered(|line| {
                        Box::pin(async move { Ok(line.get("display_type").await? == v!("payment_term")) })
                    })
                    .await?;
                let show_discount_details = invoice
                    .recs("invoice_payment_term_id")
                    .await?
                    .get("early_discount")
                    .await?
                    .is_truthy();
                invoice.set("show_discount_details", Value::from(show_discount_details)).await?;
                invoice
                    .set(
                        "show_payment_term_details",
                        Value::from(payment_term_lines.len() > 1 || show_discount_details),
                    )
                    .await?;
            } else {
                invoice.set("show_discount_details", Value::Bool(false)).await?;
                invoice.set("show_payment_term_details", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}
