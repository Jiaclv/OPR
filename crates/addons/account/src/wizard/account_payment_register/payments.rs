//! Port of `odoo/addons/account/wizard/account_payment_register.py`, the
//! LOW-LEVEL METHODS section (`default_get`, line 1005) and the BUSINESS
//! METHODS section (lines 1064-1450): the `_create_payments` flow and the
//! action methods (unit account-wiz-account_payment_register).

use odoo::prelude::*;

use odoo_orm::domains::Domain;
use odoo_orm::method::{Params, Ret};
use odoo_orm::records::{ContextReplace, Records};

use super::{
    batches_of_value, batches_value_of, command_link, command_set, currency_convert, currency_is_zero,
    get_batches, ids_list_value_of, ids_of_value, m2o_id_value, payments_of_to_process, pv,
    rec_ids_value_of, ret_bool, ret_object, ret_records, ret_value, sum_mapped, to_process_items_of,
    to_process_value_of, total_amounts_to_pay, Batch, ToProcess,
};

/// The database id of a singleton recordset (Python `recordset.id`); a new id
/// has no database id.
fn db_id(recs: &Records) -> OdooResult<i64> {
    recs.int_ids()?
        .into_iter()
        .next()
        .ok_or_else(|| OdooError::missing(format!("the first record of {recs} has no database id")))
}

/// The 3-tuple of recordsets `payment._seek_for_lines()` returns; the
/// recordsets travel as id lists (contract with the `account.payment` port).
fn seek_for_lines(recs: &Records, value: &Value) -> OdooResult<(Records, Records, Records)> {
    let parts = value
        .as_slice()
        .filter(|parts| parts.len() == 3)
        .ok_or_else(|| OdooError::internal("_seek_for_lines did not return a (liquidity, counterpart, write-off) triple of id lists"))?;
    let browse = |value: &Value| recs.model("account.move.line").browse(ids_of_value(value));
    Ok((browse(&parts[0]), browse(&parts[1]), browse(&parts[2])))
}

// ---------------------------------------------------------------------------
// LOW-LEVEL METHODS (account_payment_register.py:1000-1058).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `default_get(self, fields)` (account_payment_register.py:1005) — `@api.model`.
    pub async fn default_get(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields: Vec<String> = p.get("fields", Vec::new())?;
        p.done()?;
        // res = super().default_get(fields)
        let fields_value =
            Value::from_vec(fields.iter().map(|name| Value::from(name.as_str())).collect::<Vec<_>>());
        let mut res = match cx.call_super(recs, &[fields_value], kwargs).await? {
            Ret::Value(value) => Object::from_value(&value)?,
            _ => return Err(OdooError::internal("default_get did not return a dict")),
        };

        if fields.iter().any(|name| name == "line_ids") && !res.contains_key("line_ids") {
            // Retrieve moves to pay from the context.
            let active_model = recs.env().context().get("active_model").and_then(Value::as_str);
            let active_ids =
                recs.env().context().get("active_ids").cloned().unwrap_or_else(|| v!([]));
            let lines = match active_model {
                Some("account.move") => {
                    recs.model("account.move").browse(ids_of_value(&active_ids)).recs("line_ids").await?
                }
                Some("account.move.line") => recs.model("account.move.line").browse(ids_of_value(&active_ids)),
                _ => {
                    return Err(OdooError::user(
                        "The register payment wizard should only be called on account.move or account.move.line records.",
                    ));
                }
            };

            if let Some(journal_id) = res.get("journal_id").cloned() {
                let journal = recs.model("account.journal").browse(ids_of_value(&journal_id));
                let companies = lines.recs("company_id").await?;
                let check_domain = ret_value(
                    recs.model("account.journal")
                        .call("_check_company_domain", &[rec_ids_value_of(&companies)?], &Object::new())
                        .await?,
                    "account.journal._check_company_domain",
                )?;
                let empty = Vec::new();
                let mut domain = check_domain.as_slice().unwrap_or(&empty).to_vec();
                domain.push(v!(["type", "in", v!(["bank", "cash", "credit"])]));
                let filtered = journal
                    .filtered_domain(&Domain::new(&Value::from_vec(domain))?)
                    .await?;
                if filtered.is_empty() {
                    // default can be inherited from the list view, should be computed instead
                    res.shift_remove("journal_id");
                }
            }

            // Keep lines having a residual amount to pay.
            let mut available_lines = recs.model("account.move.line");
            let valid_account_types = ret_value(
                recs.model("account.payment")
                    .call("_get_valid_payment_account_types", &[], &Object::new())
                    .await?,
                "account.payment._get_valid_payment_account_types",
            )?;
            for line in lines.iter() {
                let account_type = line.get("account_type").await?;
                let valid = valid_account_types
                    .as_slice()
                    .is_some_and(|items| items.iter().any(|item| item.py_eq(&account_type)));
                if !valid {
                    continue;
                }
                let currency = line.recs("currency_id").await?;
                if !currency.is_empty() {
                    let residual_currency = line
                        .get("amount_residual_currency")
                        .await?
                        .to_f64()
                        .unwrap_or(0.0);
                    if currency_is_zero(&currency, residual_currency).await? {
                        continue;
                    }
                } else {
                    let company_currency = line.recs("company_currency_id").await?;
                    let residual = line.get("amount_residual").await?.to_f64().unwrap_or(0.0);
                    if currency_is_zero(&company_currency, residual).await? {
                        continue;
                    }
                }
                available_lines = available_lines.union_one(&line)?;
            }

            // Check.
            if available_lines.is_empty() {
                return Err(OdooError::user(
                    "There's nothing left to pay for the selected journal items, so no payment registration is necessary. You've got your finances under control like a boss!",
                ));
            }
            if lines.recs("company_id").await?.recs("root_id").await?.len() > 1 {
                return Err(OdooError::user(
                    "You can't create payments for entries belonging to different companies.",
                ));
            }
            let sibling = ret_bool(
                recs.call("_from_sibling_companies", &[rec_ids_value_of(&lines)?], &Object::new()).await?,
                "_from_sibling_companies",
            )?;
            let roots = lines.recs("company_id").await?.recs("root_id").await?;
            let user_companies = recs.env().user().recs("company_ids").await?;
            if sibling && !user_companies.contains(&roots)? {
                return Err(OdooError::user(
                    "You can't create payments for entries belonging to different branches without access to parent company.",
                ));
            }
            // len(set(available_lines.mapped('account_type'))) > 1
            let mut account_types: std::collections::HashSet<String> = std::collections::HashSet::new();
            for value in available_lines.mapped("account_type").await? {
                account_types.insert(value.to_string());
            }
            if account_types.len() > 1 {
                return Err(OdooError::user(
                    "You can't register payments for both inbound and outbound moves at the same time.",
                ));
            }
            for move_ in available_lines.recs("move_id").await?.iter() {
                if move_.get("payment_state").await? == v!("blocked") {
                    return Err(OdooError::user("You cannot register payments for blocked invoices."));
                }
            }

            res.insert(
                "line_ids".to_string(),
                Value::from_vec(vec![command_set(available_lines.int_ids()?)]),
            );
        }

        Ok(Ret::Value(Value::Object(res)))
    }
}

// ---------------------------------------------------------------------------
// BUSINESS METHODS (account_payment_register.py:1060-1450).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_get_payment_display_partner(self, lines, fallback_partner_id)` (account_payment_register.py:1065)
    /// — `@api.model`. The `lines` argument travels as ids.
    pub async fn _get_payment_display_partner(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let lines_value: Value = p.get("lines", Value::Bool(false))?;
        let fallback_partner_id: Value = p.get("fallback_partner_id", Value::Bool(false))?;
        p.done()?;
        // Lines have partner_id forced to the commercial partner.
        // The display partner for payment therefore lives in move_id.partner_id.
        let lines = recs.model("account.move.line").browse(ids_of_value(&lines_value));
        let display_partners = lines.recs("move_id").await?.recs("partner_id").await?;
        if display_partners.len() == 1 {
            Ok(Ret::Value(m2o_id_value(&display_partners)))
        } else {
            Ok(Ret::Value(fallback_partner_id))
        }
    }
}

odoo_orm::method! {
    /// `_create_payment_vals_from_wizard(self, batch_result)` (account_payment_register.py:1071).
    pub async fn _create_payment_vals_from_wizard(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let batch_value: Value = p.get("batch_result", Value::Bool(false))?;
        p.done()?;
        let mut batches = batches_of_value(recs, &batch_value)?;
        let batch = batches
            .pop()
            .ok_or_else(|| OdooError::internal("a serialized batch_result carries no batch"))?;
        let payment_type = recs.get("payment_type").await?;
        let payment_difference = recs.get("payment_difference").await?.to_f64().unwrap_or(0.0);
        let currency = recs.recs("currency_id").await?;
        let payment_date = recs.get("payment_date").await?;
        let company = recs.recs("company_id").await?;
        let company_currency = company.recs("currency_id").await?;

        let mut payment_vals = Object::new();
        payment_vals.insert("date".to_string(), recs.get("payment_date").await?);
        payment_vals.insert("amount".to_string(), recs.get("amount").await?);
        payment_vals.insert("payment_type".to_string(), payment_type.clone());
        payment_vals.insert("partner_type".to_string(), recs.get("partner_type").await?);
        payment_vals.insert("memo".to_string(), recs.get("communication").await?);
        payment_vals.insert("journal_id".to_string(), m2o_id_value(&recs.recs("journal_id").await?));
        payment_vals.insert("company_id".to_string(), m2o_id_value(&company));
        payment_vals.insert("currency_id".to_string(), m2o_id_value(&currency));
        payment_vals.insert(
            "partner_id".to_string(),
            ret_value(
                recs.call(
                    "_get_payment_display_partner",
                    &[rec_ids_value_of(&recs.recs("line_ids").await?)?, m2o_id_value(&recs.recs("partner_id").await?)],
                    &Object::new(),
                )
                .await?,
                "_get_payment_display_partner",
            )?,
        );
        payment_vals.insert("partner_bank_id".to_string(), m2o_id_value(&recs.recs("partner_bank_id").await?));
        payment_vals.insert(
            "payment_method_line_id".to_string(),
            m2o_id_value(&recs.recs("payment_method_line_id").await?),
        );
        payment_vals.insert(
            "destination_account_id".to_string(),
            m2o_id_value(&recs.recs("line_ids").await?.at(0)?.recs("account_id").await?),
        );
        payment_vals.insert("write_off_line_vals".to_string(), Value::Array(Vec::new()));

        if recs.get("payment_difference_handling").await? == v!("reconcile") {
            if recs.get("early_payment_discount_mode").await?.is_truthy() {
                let mut epd_aml_values_list: Vec<Value> = Vec::new();
                for aml in batch.lines.iter() {
                    let move_ = aml.recs("move_id").await?;
                    let eligible = ret_bool(
                        move_
                            .call(
                                "_is_eligible_for_early_payment_discount",
                                &[m2o_id_value(&currency), payment_date.clone()],
                                &Object::new(),
                            )
                            .await?,
                        "move._is_eligible_for_early_payment_discount",
                    )?;
                    if eligible {
                        let amount_residual_currency = aml
                            .get("amount_residual_currency")
                            .await?
                            .to_f64()
                            .ok_or_else(|| OdooError::internal("amount_residual_currency is not a float"))?;
                        // aml.currency_id._convert(-..., aml.company_currency_id, date=...)
                        let balance = currency_convert(
                            &aml.recs("currency_id").await?,
                            -amount_residual_currency,
                            &aml.recs("company_currency_id").await?,
                            None,
                            &payment_date,
                        )
                        .await?;
                        let mut item = Object::new();
                        item.insert("aml".to_string(), rec_ids_value_of(&aml)?);
                        item.insert("amount_currency".to_string(), Value::from(-amount_residual_currency));
                        item.insert("balance".to_string(), Value::from(balance));
                        epd_aml_values_list.push(Value::Object(item));
                    }
                }

                let open_amount_currency =
                    payment_difference * if payment_type == v!("outbound") { -1.0 } else { 1.0 };
                let open_balance = currency_convert(
                    &currency,
                    open_amount_currency,
                    &company_currency,
                    Some(&company),
                    &payment_date,
                )
                .await?;
                let early_payment_values = ret_object(
                    recs.model("account.move")
                        .call(
                            "_get_invoice_counterpart_amls_for_early_payment_discount",
                            &[Value::from_vec(epd_aml_values_list), Value::from(open_balance)],
                            &Object::new(),
                        )
                        .await?,
                    "account.move._get_invoice_counterpart_amls_for_early_payment_discount",
                )?;
                for (_, aml_values_list) in early_payment_values.iter() {
                    if let Some(Value::Array(items)) = payment_vals.get_mut("write_off_line_vals") {
                        if let Some(list) = aml_values_list.as_slice() {
                            items.extend(list.iter().cloned());
                        }
                    }
                }
            } else if !currency_is_zero(&currency, payment_difference).await? {
                if recs.get("writeoff_is_exchange_account").await?.is_truthy() {
                    // Force the rate when computing the 'balance' only when the payment has a foreign currency.
                    // If not, the rate is forced during the reconciliation to put the difference directly on the
                    // exchange difference.
                    if currency != recs.recs("company_currency_id").await? {
                        payment_vals.insert(
                            "force_balance".to_string(),
                            Value::from(sum_mapped(&batch.lines, "amount_residual").await?),
                        );
                    }
                } else {
                    let write_off_amount_currency = if payment_type == v!("inbound") {
                        // Receive money.
                        payment_difference
                    } else {
                        // Send money.
                        -payment_difference
                    };
                    let balance = currency_convert(
                        &currency,
                        write_off_amount_currency,
                        &company_currency,
                        Some(&company),
                        &payment_date,
                    )
                    .await?;
                    let mut write_off = Object::new();
                    write_off.insert("name".to_string(), recs.get("writeoff_label").await?);
                    write_off.insert(
                        "account_id".to_string(),
                        m2o_id_value(&recs.recs("writeoff_account_id").await?),
                    );
                    write_off.insert(
                        "partner_id".to_string(),
                        m2o_id_value(&recs.recs("partner_id").await?.recs("commercial_partner_id").await?),
                    );
                    write_off.insert("currency_id".to_string(), m2o_id_value(&currency));
                    write_off.insert("amount_currency".to_string(), Value::from(write_off_amount_currency));
                    write_off.insert("balance".to_string(), Value::from(balance));
                    if let Some(Value::Array(items)) = payment_vals.get_mut("write_off_line_vals") {
                        items.push(Value::Object(write_off));
                    }
                }
            }
        }

        Ok(Ret::Value(Value::Object(payment_vals)))
    }
}

odoo_orm::method! {
    /// `_create_payment_vals_from_batch(self, batch_result)` (account_payment_register.py:1132).
    pub async fn _create_payment_vals_from_batch(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let batch_value: Value = p.get("batch_result", Value::Bool(false))?;
        p.done()?;
        let mut batches = batches_of_value(recs, &batch_value)?;
        let batch = batches
            .pop()
            .ok_or_else(|| OdooError::internal("a serialized batch_result carries no batch"))?;
        let batch_values = ret_object(
            recs.call(
                "_get_wizard_values_from_batch",
                &[batches_value_of(std::slice::from_ref(&batch))?],
                &Object::new(),
            )
            .await?,
            "_get_wizard_values_from_batch",
        )?;

        let partner_bank_id = if batch_values.get("payment_type") == Some(&v!("inbound")) {
            m2o_id_value(&recs.recs("journal_id").await?.recs("bank_account_id").await?)
        } else {
            pv(&batch.payment_values, "partner_bank_id")
        };

        let mut payment_method_line = recs.recs("payment_method_line_id").await?;
        if batch_values.get("payment_type") != Some(&payment_method_line.get("payment_type").await?) {
            payment_method_line = ret_records(
                recs.recs("journal_id")
                    .await?
                    .call(
                        "_get_available_payment_method_lines",
                        &[batch_values.get("payment_type").cloned().unwrap_or(Value::Bool(false))],
                        &Object::new(),
                    )
                    .await?,
                "journal._get_available_payment_method_lines",
            )?
            .slice(0, Some(1));
        }

        let payment_type = batch_values.get("payment_type").cloned().unwrap_or(Value::Bool(false));
        let partner_type = batch_values.get("partner_type").cloned().unwrap_or(Value::Bool(false));
        let source_currency_id = batch_values.get("source_currency_id").cloned().unwrap_or(Value::Bool(false));
        let source_amount_currency = batch_values
            .get("source_amount_currency")
            .and_then(Value::to_f64)
            .unwrap_or(0.0);
        let payment_date = recs.get("payment_date").await?;
        let company = recs.recs("company_id").await?;

        let mut payment_vals = Object::new();
        payment_vals.insert("date".to_string(), payment_date.clone());
        payment_vals.insert("amount".to_string(), Value::from(source_amount_currency));
        payment_vals.insert("payment_type".to_string(), payment_type.clone());
        payment_vals.insert("partner_type".to_string(), partner_type);
        payment_vals.insert(
            "memo".to_string(),
            ret_value(
                recs.call("_get_communication", &[rec_ids_value_of(&batch.lines)?], &Object::new()).await?,
                "_get_communication",
            )?,
        );
        payment_vals.insert("journal_id".to_string(), m2o_id_value(&recs.recs("journal_id").await?));
        payment_vals.insert("company_id".to_string(), m2o_id_value(&company));
        payment_vals.insert("currency_id".to_string(), source_currency_id.clone());
        payment_vals.insert(
            "partner_id".to_string(),
            ret_value(
                recs.call(
                    "_get_payment_display_partner",
                    &[rec_ids_value_of(&batch.lines)?, batch_values.get("partner_id").cloned().unwrap_or(Value::Bool(false))],
                    &Object::new(),
                )
                .await?,
                "_get_payment_display_partner",
            )?,
        );
        payment_vals.insert(
            "payment_method_line_id".to_string(),
            m2o_id_value(&payment_method_line),
        );
        payment_vals.insert(
            "destination_account_id".to_string(),
            m2o_id_value(&batch.lines.at(0)?.recs("account_id").await?),
        );
        payment_vals.insert("write_off_line_vals".to_string(), Value::Array(Vec::new()));

        // In case it is false, we don't add it to the create vals so that
        // _compute_partner_bank_id is executed at payment creation
        if partner_bank_id.is_truthy() {
            payment_vals.insert("partner_bank_id".to_string(), partner_bank_id);
        }

        let total_amount_values = total_amounts_to_pay(recs, std::slice::from_ref(&batch)).await?;
        let total_amount = total_amount_values.amount_by_default;
        let currency = recs.model("res.currency").browse(ids_of_value(&source_currency_id));
        if total_amount_values.epd_applied {
            payment_vals.insert("amount".to_string(), Value::from(total_amount));

            let mut epd_aml_values_list: Vec<Value> = Vec::new();
            // Python reads `aml.company_currency_id` after the loop (the last
            // `aml` of the iteration, always present when the EPD applies).
            let mut last_aml_company_currency: Option<Records> = None;
            for aml in batch.lines.iter() {
                let move_ = aml.recs("move_id").await?;
                let eligible = ret_bool(
                    move_
                        .call(
                            "_is_eligible_for_early_payment_discount",
                            &[m2o_id_value(&currency), payment_date.clone()],
                            &Object::new(),
                        )
                        .await?,
                    "move._is_eligible_for_early_payment_discount",
                )?;
                if eligible {
                    let amount_residual_currency = aml
                        .get("amount_residual_currency")
                        .await?
                        .to_f64()
                        .ok_or_else(|| OdooError::internal("amount_residual_currency is not a float"))?;
                    let company_currency = aml.recs("company_currency_id").await?;
                    let balance = currency_convert(
                        &currency,
                        -amount_residual_currency,
                        &company_currency,
                        Some(&company),
                        &payment_date,
                    )
                    .await?;
                    let mut item = Object::new();
                    item.insert("aml".to_string(), rec_ids_value_of(&aml)?);
                    item.insert("amount_currency".to_string(), Value::from(-amount_residual_currency));
                    item.insert("balance".to_string(), Value::from(balance));
                    epd_aml_values_list.push(Value::Object(item));
                    last_aml_company_currency = Some(company_currency);
                }
            }

            let open_amount_currency = (source_amount_currency - total_amount)
                * if payment_type == v!("outbound") { -1.0 } else { 1.0 };
            let aml_company_currency = last_aml_company_currency.ok_or_else(|| {
                OdooError::internal(
                    "_create_payment_vals_from_batch: no eligible aml for the early payment discount",
                )
            })?;
            let open_balance = currency_convert(
                &currency,
                open_amount_currency,
                &aml_company_currency,
                Some(&company),
                &payment_date,
            )
            .await?;
            let early_payment_values = ret_object(
                recs.model("account.move")
                    .call(
                        "_get_invoice_counterpart_amls_for_early_payment_discount",
                        &[Value::from_vec(epd_aml_values_list), Value::from(open_balance)],
                        &Object::new(),
                    )
                    .await?,
                "account.move._get_invoice_counterpart_amls_for_early_payment_discount",
            )?;
            for (_, aml_values_list) in early_payment_values.iter() {
                if let Some(Value::Array(items)) = payment_vals.get_mut("write_off_line_vals") {
                    if let Some(list) = aml_values_list.as_slice() {
                        items.extend(list.iter().cloned());
                    }
                }
            }
        }

        Ok(Ret::Value(Value::Object(payment_vals)))
    }
}

odoo_orm::method! {
    /// `_init_payments(self, to_process, edit_mode=False)` (account_payment_register.py:1189):
    /// create the payments.
    ///
    /// `to_process`: the serialized entries (`to_reconcile`/`payment` as ids);
    /// the payments are returned in the order of `to_process`, and the caller
    /// re-associates them by index (Python mutates `vals['payment']` on the
    /// dicts it owns, which cannot travel through the dynamic call).
    pub async fn _init_payments(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let to_process_value: Value = p.get("to_process", Value::Bool(false))?;
        let edit_mode: bool = p.get("edit_mode", false)?;
        p.done()?;
        let mut to_process = to_process_items_of(recs, &to_process_value)?;

        let create_vals_list: Vec<Object> =
            to_process.iter().map(|entry| entry.create_vals.clone()).collect();
        let payments = recs
            .model("account.payment")
            .with_context(vals! {"skip_invoice_sync": true})
            .create(create_vals_list)
            .await?;
        // avoid propagating the 'skip_invoice_sync' context more than necessary
        let payments = payments.with_env(recs.env().clone());

        for (payment, vals) in payments.iter().zip(to_process.iter_mut()) {
            // If payments are made using a currency different than the source one, ensure the balance match exactly in
            // order to fully paid the source journal items.
            // For example, suppose a new currency B having a rate 100:1 regarding the company currency A.
            // If you try to pay 12.15A using 0.12B, the computed balance will be 12.00A for the payment instead of 12.15A.
            if edit_mode && !payment.recs("move_id").await?.is_empty() {
                let lines = vals.to_reconcile.clone();

                // Batches are made using the same currency so making 'lines.currency_id' is ok.
                let payment_currency = payment.recs("currency_id").await?;
                if payment_currency != lines.recs("currency_id").await? {
                    // liquidity_lines, counterpart_lines, writeoff_lines = payment._seek_for_lines()
                    let seek = ret_value(
                        payment.call("_seek_for_lines", &[], &Object::new()).await?,
                        "payment._seek_for_lines",
                    )?;
                    let (liquidity_lines, counterpart_lines, _writeoff_lines) = seek_for_lines(recs, &seek)?;
                    let source_balance = sum_mapped(&lines, "amount_residual").await?.abs();
                    let payment_rate = if liquidity_lines.slice(0, Some(1)).get("balance").await?.is_truthy() {
                        let first = liquidity_lines.at(0)?;
                        let amount_currency = first
                            .get("amount_currency")
                            .await?
                            .to_f64()
                            .ok_or_else(|| OdooError::internal("amount_currency is not a float"))?;
                        let balance = first
                            .get("balance")
                            .await?
                            .to_f64()
                            .ok_or_else(|| OdooError::internal("balance is not a float"))?;
                        amount_currency / balance
                    } else {
                        0.0
                    };
                    let source_balance_converted = source_balance.abs() * payment_rate;

                    // Translate the balance into the payment currency is order to be able to compare them.
                    // In case in both have the same value (12.15 * 0.01 ~= 0.12 in our example), it means the user
                    // attempt to fully paid the source lines and then, we need to manually fix them to get a perfect
                    // match.
                    let payment_balance = sum_mapped(&counterpart_lines, "balance").await?.abs();
                    let payment_amount_currency = sum_mapped(&counterpart_lines, "amount_currency").await?.abs();
                    if !currency_is_zero(&payment_currency, source_balance_converted - payment_amount_currency)
                        .await?
                    {
                        continue;
                    }

                    let delta_balance = source_balance - payment_balance;

                    // Balance are already the same.
                    if currency_is_zero(&recs.recs("company_currency_id").await?, delta_balance).await? {
                        continue;
                    }

                    // Fix the balance but make sure to peek the liquidity and counterpart lines first.
                    let debit_lines = liquidity_lines.concat_one(&counterpart_lines)?.filtered_field("debit").await?;
                    let credit_lines =
                        liquidity_lines.concat_one(&counterpart_lines)?.filtered_field("credit").await?;

                    if !debit_lines.is_empty() && !credit_lines.is_empty() {
                        let debit = debit_lines.at(0)?;
                        let credit = credit_lines.at(0)?;
                        let debit_amount = debit
                            .get("debit")
                            .await?
                            .to_f64()
                            .ok_or_else(|| OdooError::internal("debit is not a float"))?
                            + delta_balance;
                        let credit_amount = credit
                            .get("credit")
                            .await?
                            .to_f64()
                            .ok_or_else(|| OdooError::internal("credit is not a float"))?
                            + delta_balance;
                        payment
                            .recs("move_id")
                            .await?
                            .write(vals! {
                                "line_ids": v!([
                                    v!([1, db_id(&debit)?, v!({"debit": debit_amount})]),
                                    v!([1, db_id(&credit)?, v!({"credit": credit_amount})]),
                                ])
                            })
                            .await?;
                    }
                }
            }
        }
        Ok(Ret::Records(payments))
    }
}

odoo_orm::method! {
    /// `_post_payments(self, to_process, edit_mode=False)` (account_payment_register.py:1251):
    /// post the newly created payments.
    pub async fn _post_payments(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let to_process_value: Value = p.get("to_process", Value::Bool(false))?;
        let _edit_mode: bool = p.get("edit_mode", false)?;
        p.done()?;
        let to_process = to_process_items_of(recs, &to_process_value)?;
        let payments = payments_of_to_process(recs, &to_process).await?;
        payments
            .with_context(vals! {"skip_sale_auto_invoice_send": true})
            .call("action_post", &[], &Object::new())
            .await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_reconcile_payments(self, to_process, edit_mode=False)` (account_payment_register.py:1266):
    /// reconcile the payments.
    pub async fn _reconcile_payments(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let to_process_value: Value = p.get("to_process", Value::Bool(false))?;
        let _edit_mode: bool = p.get("edit_mode", false)?;
        p.done()?;
        let to_process = to_process_items_of(recs, &to_process_value)?;
        let valid_account_types = ret_value(
            recs.model("account.payment")
                .call("_get_valid_payment_account_types", &[], &Object::new())
                .await?,
            "account.payment._get_valid_payment_account_types",
        )?;
        let domain = v!([
            v!(["parent_state", "=", "posted"]),
            v!(["account_type", "in", valid_account_types]),
            v!(["reconciled", "=", Value::Bool(false)]),
        ]);
        for vals in to_process {
            let payment = vals
                .payment
                .ok_or_else(|| OdooError::internal("to_process: an entry has no payment (_init_payments did not run)"))?;
            let payment_lines = payment
                .recs("move_id")
                .await?
                .recs("line_ids")
                .await?
                .filtered_domain(&Domain::new(&domain)?)
                .await?;
            let lines = vals.to_reconcile.with_env(payment.env().clone());
            let mut extra_context = Object::new();
            if let Some(rate) = vals.rate {
                extra_context.insert("forced_rate_from_register_payment".to_string(), Value::from(rate));
            }

            for account in payment_lines.recs("account_id").await?.iter() {
                (payment_lines.concat_one(&lines)?)
                    .with_context(extra_context.clone())
                    .filtered_domain(&Domain::new(&v!([
                        v!(["account_id", "=", db_id(&account)?]),
                        v!(["reconciled", "=", Value::Bool(false)]),
                    ]))?)
                    .await?
                    .call("reconcile", &[], &Object::new())
                    .await?;
            }
            lines
                .recs("move_id")
                .await?
                .set("matched_payment_ids", Value::from_vec(vec![command_link(db_id(&payment)?)]))
                .await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_create_payments(self)` (account_payment_register.py:1297).
    pub async fn _create_payments(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let mut batches: Vec<Batch> = Vec::new();
        // Skip batches that are not valid (bank account not setup or not trusted but required)
        for batch in get_batches(recs).await? {
            let batch_account = ret_records(
                recs.call(
                    "_get_batch_account",
                    &[batches_value_of(std::slice::from_ref(&batch))?],
                    &Object::new(),
                )
                .await?,
                "_get_batch_account",
            )?;
            if recs.get("require_partner_bank_account").await?.is_truthy()
                && (batch_account.is_empty() || !batch_account.get("allow_out_payment").await?.is_truthy())
            {
                continue;
            }
            batches.push(batch);
        }

        if batches.is_empty() {
            return Err(OdooError::user(format!(
                "To record payments with {}, the recipient bank account must be manually validated. You should go on the partner bank account in order to validate it.",
                recs.recs("payment_method_line_id").await?.get("name").await?,
            )));
        }

        let edit_mode = recs.get("can_edit_wizard").await?.is_truthy()
            && (batches[0].lines.len() == 1 || recs.get("group_payment").await?.is_truthy());
        let mut to_process: Vec<ToProcess> = Vec::new();

        if edit_mode {
            let first_batch_result =
                batches.first().cloned().ok_or_else(|| OdooError::internal("_create_payments: no batch"))?;
            let payment_vals = ret_object(
                recs.call(
                    "_create_payment_vals_from_wizard",
                    &[batches_value_of(std::slice::from_ref(&first_batch_result))?],
                    &Object::new(),
                )
                .await?,
                "_create_payment_vals_from_wizard",
            )?;
            let mut to_process_values = ToProcess {
                create_vals: payment_vals,
                to_reconcile: first_batch_result.lines.clone(),
                batch: first_batch_result,
                payment: None,
                rate: None,
            };

            // Force the rate during the reconciliation to put the difference directly on the
            // exchange difference.
            if recs.get("writeoff_is_exchange_account").await?.is_truthy()
                && recs.recs("currency_id").await? == recs.recs("company_currency_id").await?
            {
                let total_batch_residual =
                    sum_mapped(&to_process_values.to_reconcile, "amount_residual_currency").await?;
                let amount = recs.get("amount").await?.to_f64().unwrap_or(0.0);
                to_process_values.rate =
                    Some(if amount != 0.0 { (total_batch_residual / amount).abs() } else { 0.0 });
            }

            to_process.push(to_process_values);
        } else {
            let installments_mode = recs.get("installments_mode").await?;
            let lines_to_pay = if installments_mode == v!("next")
                || installments_mode == v!("overdue")
                || installments_mode == v!("before_date")
            {
                total_amounts_to_pay(recs, &batches).await?.lines
            } else {
                recs.recs("line_ids").await?
            };
            if !recs.get("group_payment").await?.is_truthy() {
                // Don't group payments: Create one batch per move.
                let mut new_batches: Vec<Batch> = Vec::new();
                for batch_result in &batches {
                    let mut sub_batches: Vec<(i64, Batch)> = Vec::new();
                    for line in batch_result.lines.iter() {
                        if !lines_to_pay.contains(&line)? {
                            continue;
                        }
                        let move_id = db_id(&line.recs("move_id").await?)?;
                        match sub_batches.iter_mut().find(|(key, _)| *key == move_id) {
                            Some((_, sub)) => sub.lines = sub.lines.concat_one(&line)?,
                            None => {
                                let line_key = ret_value(
                                    recs.call("_get_line_batch_key", &[rec_ids_value_of(&line)?], &Object::new())
                                        .await?,
                                    "_get_line_batch_key",
                                )?;
                                let mut payment_values = batch_result.payment_values.clone();
                                payment_values.insert(
                                    "payment_type".to_string(),
                                    if line.get("balance").await?.to_f64().unwrap_or(0.0) > 0.0 {
                                        v!("inbound")
                                    } else {
                                        v!("outbound")
                                    },
                                );
                                payment_values.insert(
                                    "partner_bank_id".to_string(),
                                    line_key.get("partner_bank_id").cloned().unwrap_or(Value::Bool(false)),
                                );
                                sub_batches
                                    .push((move_id, Batch { payment_values, lines: line.clone() }));
                            }
                        }
                    }
                    new_batches.extend(sub_batches.into_iter().map(|(_, batch)| batch));
                }
                batches = new_batches;
            }

            for batch_result in &mut batches {
                batch_result.lines = batch_result.lines.intersect(&lines_to_pay)?;
            }

            for batch_result in batches.iter() {
                let create_vals = ret_object(
                    recs.call(
                        "_create_payment_vals_from_batch",
                        &[batches_value_of(std::slice::from_ref(batch_result))?],
                        &Object::new(),
                    )
                    .await?,
                    "_create_payment_vals_from_batch",
                )?;
                to_process.push(ToProcess {
                    create_vals,
                    to_reconcile: batch_result.lines.clone(),
                    batch: batch_result.clone(),
                    payment: None,
                    rate: None,
                });
            }
        }

        let lines = recs.model("account.move.line").union(batches.iter().map(|batch| batch.lines.clone()))?;
        let from_sibling_companies = ret_bool(
            recs.call("_from_sibling_companies", &[rec_ids_value_of(&lines)?], &Object::new()).await?,
            "_from_sibling_companies",
        )?;
        if from_sibling_companies {
            let roots = lines.recs("company_id").await?.recs("root_id").await?;
            let env_companies = recs.env().companies().await?;
            if !env_companies.contains(&roots)? {
                // Payment made for sibling companies, we don't want to redirect to the payments
                // to avoid access error, as it will be created as parent company.
                // Python: `self.env(context={**self.env.context, "dont_redirect_to_payments": True})`
                // — the derived environment is discarded; like Python, only its
                // registration with the transaction remains.
                let mut context = recs.env().context().clone();
                context.insert("dont_redirect_to_payments".to_string(), Value::Bool(true));
                recs.env().derived(None, Some(context), None)?;
            }
        }

        let wizard = if from_sibling_companies { recs.sudo(true) } else { recs.clone() };

        // Prevent default_ context keys to interfere with account.payment context (eg: ``default_partner_bank_id``
        // transfered from ``account.payment.register`` wizard to ``account.payment`` creation.
        let to_process_value = Value::from_vec(to_process_value_of(&to_process)?);
        let payments = ret_records(
            wizard
                .with_context(ContextReplace(odoo_tools::misc::clean_context(recs.env().context())))
                .call("_init_payments", &[to_process_value.clone()], &vals! {"edit_mode": edit_mode})
                .await?,
            "_init_payments",
        )?;
        for (entry, payment) in to_process.iter_mut().zip(payments.iter()) {
            // Python: `vals['payment'] = payment`
            entry.payment = Some(payment.clone());
        }
        wizard
            .call(
                "_post_payments",
                &[Value::from_vec(to_process_value_of(&to_process)?)],
                &vals! {"edit_mode": edit_mode},
            )
            .await?;
        wizard
            .call(
                "_reconcile_payments",
                &[Value::from_vec(to_process_value_of(&to_process)?)],
                &vals! {"edit_mode": edit_mode},
            )
            .await?;
        Ok(Ret::Records(payments.sudo(false)))
    }
}

odoo_orm::method! {
    /// `action_create_payments(self)` (account_payment_register.py:1389).
    pub async fn action_create_payments(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        if recs.get("is_register_payment_on_draft").await?.is_truthy() {
            recs.set("payment_difference_handling", v!("open")).await?;
        }
        let payments = ret_records(recs.call("_create_payments", &[], &Object::new()).await?, "_create_payments")?;

        if recs.env().context().get("dont_redirect_to_payments").is_some_and(Value::is_truthy) {
            return Ok(Ret::Value(Value::Bool(true)));
        }

        let mut action = Object::new();
        action.insert("name".to_string(), v!("Payments"));
        action.insert("type".to_string(), v!("ir.actions.act_window"));
        action.insert("res_model".to_string(), v!("account.payment"));
        action.insert("context".to_string(), v!({"create": Value::Bool(false)}));
        if payments.len() == 1 {
            action.insert("view_mode".to_string(), v!("form"));
            action.insert("res_id".to_string(), payments.id()?.to_value());
        } else {
            action.insert("view_mode".to_string(), v!("list,form"));
            action.insert(
                "domain".to_string(),
                v!([v!(["id", "in", Value::from_vec(ids_list_value_of(&payments))])]),
            );
        }
        Ok(Ret::Value(Value::Object(action)))
    }
}

odoo_orm::method! {
    /// `_fetch_duplicate_reference(self, matching_states=('draft', 'posted'))` (account_payment_register.py:983):
    /// retrieve move ids for possible duplicates of payments. Duplicates moves:
    /// - Have the same partner_id, amount and date as the payment
    /// - Are not reconciled
    /// - Represent a credit in the same account receivable or a debit in the same account payable as the payment, or
    /// - Represent a credit in outstanding receipts or debit in outstanding payments, so bank statement lines with an
    ///  outstanding counterpart can be matched, or
    /// - Are in the suspense account
    pub async fn _fetch_duplicate_reference(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let matching_states: Value = p.get("matching_states", v!(["draft", "posted"]))?;
        p.done()?;
        let mut dummy = Object::new();
        dummy.insert("company_id".to_string(), m2o_id_value(&recs.recs("company_id").await?));
        dummy.insert("partner_id".to_string(), m2o_id_value(&recs.recs("partner_id").await?));
        dummy.insert("date".to_string(), recs.get("payment_date").await?);
        dummy.insert("amount".to_string(), recs.get("amount").await?);
        dummy.insert("payment_type".to_string(), recs.get("payment_type").await?);
        let dummy = ret_records(
            recs.model("account.payment").call("new", &[Value::Object(dummy)], &Object::new()).await?,
            "account.payment.new",
        )?;
        Ok(dummy.call("_fetch_duplicate_reference", &[matching_states], &Object::new()).await?)
    }
}

odoo_orm::method! {
    /// `action_open_untrusted_bank_accounts(self)` (account_payment_register.py:1424).
    pub async fn action_open_untrusted_bank_accounts(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let untrusted_bank_ids = recs.recs("untrusted_bank_ids").await?;
        let bank_form_view = recs
            .env()
            .ref_("account.view_partner_bank_form_inherit_account", true)
            .await?
            .ok_or_else(|| OdooError::internal("account.view_partner_bank_form_inherit_account not found"))?;
        let form_view_id = bank_form_view.id()?.to_value();
        if untrusted_bank_ids.len() == 1 {
            let mut action = Object::new();
            action.insert("view_mode".to_string(), v!("form"));
            action.insert("res_model".to_string(), v!("res.partner.bank"));
            action.insert("type".to_string(), v!("ir.actions.act_window"));
            action.insert("res_id".to_string(), untrusted_bank_ids.id()?.to_value());
            action.insert("views".to_string(), v!([v!([form_view_id, v!("form")])]));
            Ok(Ret::Value(Value::Object(action)))
        } else {
            let mut action = Object::new();
            action.insert("type".to_string(), v!("ir.actions.act_window"));
            action.insert("res_model".to_string(), v!("res.partner.bank"));
            action.insert(
                "views".to_string(),
                v!([v!([Value::Bool(false), v!("list")]), v!([form_view_id, v!("form")])]),
            );
            action.insert(
                "domain".to_string(),
                v!([v!(["id", "in", Value::from_vec(ids_list_value_of(&untrusted_bank_ids))])]),
            );
            Ok(Ret::Value(Value::Object(action)))
        }
    }
}

odoo_orm::method! {
    /// `action_open_missing_account_partners(self)` (account_payment_register.py:1444).
    pub async fn action_open_missing_account_partners(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let missing_account_partners = recs.recs("missing_account_partners").await?;
        let mut kwargs_call = Object::new();
        if missing_account_partners.len() > 1 {
            let list_view = recs
                .env()
                .ref_("account.partner_missing_account_list_view", true)
                .await?
                .ok_or_else(|| OdooError::internal("account.partner_missing_account_list_view not found"))?;
            kwargs_call.insert(
                "views".to_string(),
                v!([v!([list_view.id()?.to_value(), v!("list")]), v!([Value::Bool(false), v!("form")])]),
            );
        }
        missing_account_partners.call("_get_records_action", &[], &kwargs_call).await
    }
}
