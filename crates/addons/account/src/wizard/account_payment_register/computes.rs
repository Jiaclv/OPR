//! Port of `odoo/addons/account/wizard/account_payment_register.py`, the
//! COMPUTE METHODS section (lines 326-981): `_compute_batches` and every
//! other `_compute_*` except the amount ones of `amounts.rs`
//! (unit account-wiz-account_payment_register).

use std::collections::{HashMap, HashSet};

use odoo::prelude::*;

use odoo_orm::identifiers::Id;
use odoo_orm::method::{Params, Ret};

use super::helpers::{batch_key_of, BatchKey};
use super::{
    batches_value_of, command_set, get_batches, ids_list_value_of, ids_of_value, m2o_id_value,
    min_by_parent_chain, pv, rec_ids_value_of, ret_bool, ret_object, ret_records, ret_value,
    sum_mapped, total_amounts_to_pay, TotalAmounts,
};

/// One accumulating batch of `_compute_batches`: Python's
/// `defaultdict(lambda: {'lines': self.env['account.move.line']})` entry,
/// `payment_values` being the dict `_get_line_batch_key` returned (then
/// extended with `payment_type`).
struct BatchAcc {
    payment_values: Object,
    lines: Vec<Id>,
}

/// Python: `all(other_vals['payment_values'][k] == v for k, v in
/// vals['payment_values'].items() if k not in ('partner_bank_id', 'payment_type'))`.
pub(crate) fn payment_values_equal_except(left: &Object, other: &Object) -> bool {
    left.iter().all(|(key, value)| {
        matches!(key.as_str(), "partner_bank_id" | "payment_type")
            || other.get(key).is_some_and(|other_value| other_value.py_eq(value))
    })
}

/// Python `code in self.env['account.payment']._get_method_codes_*()`: the
/// code of the payment method line against the list the dynamic call returns.
fn code_in(code: &Value, codes: &Value) -> bool {
    code.is_truthy()
        && codes.as_slice().is_some_and(|items| items.iter().any(|item| item.py_eq(code)))
}

odoo_orm::method! {
    /// `_compute_show_payment_difference(self)` (account_payment_register.py:331).
    pub async fn _compute_show_payment_difference(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let payment_difference = wizard.get("payment_difference").await?.to_f64().unwrap_or(0.0);
            let early_payment_discount_mode = wizard.get("early_payment_discount_mode").await?.is_truthy();
            let can_edit_wizard = wizard.get("can_edit_wizard").await?.is_truthy();
            let can_group_payments = wizard.get("can_group_payments").await?.is_truthy();
            let group_payment = wizard.get("group_payment").await?.is_truthy();
            let payment_account = wizard.recs("payment_method_line_id").await?.recs("payment_account_id").await?;
            let show = payment_difference != 0.0
                && !early_payment_discount_mode
                && can_edit_wizard
                && (!can_group_payments || group_payment)
                && !payment_account.is_empty();
            wizard.set("show_payment_difference", Value::from(show)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_batches(self)` (account_payment_register.py:342): group the
    /// account.move.line linked to the wizard together.
    ///
    /// Lines are grouped if they share 'partner_id','account_id','currency_id' &
    /// 'partner_type' and if 0 or 1 partner_bank_id can be determined for the
    /// group.
    ///
    /// Computes a list of batches, each one containing:
    /// * payment_values:   A dictionary of payment values.
    /// * lines:            An account.move.line recordset.
    ///
    /// (The batches are stored serialized on the `batches` Json field:
    /// `lines` as ids, like everywhere the batches travel.)
    pub async fn _compute_batches(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let lines = wizard.recs("line_ids").await?.origin();

            if lines.recs("company_id").await?.recs("root_id").await?.len() > 1 {
                return Err(OdooError::user(
                    "You can't create payments for entries belonging to different companies.",
                ));
            }
            if lines.is_empty() {
                return Err(OdooError::user(
                    "You can't open the register payment wizard without at least one receivable/payable line.",
                ));
            }

            // batches = defaultdict(lambda: {'lines': self.env['account.move.line']}):
            // an ordered map from the batch key to its accumulated values.
            let mut batches: Vec<(BatchKey, BatchAcc)> = Vec::new();
            let mut batch_index: HashMap<BatchKey, usize> = HashMap::new();
            // banks_per_partner = defaultdict(lambda: {'inbound': OrderedSet(), 'outbound': OrderedSet()})
            let mut banks_per_partner: HashMap<Option<i64>, (Vec<Value>, Vec<Value>)> = HashMap::new();
            for line in lines.iter() {
                let key_value = ret_value(
                    wizard.call("_get_line_batch_key", &[rec_ids_value_of(&line)?], &Object::new()).await?,
                    "_get_line_batch_key",
                )?;
                let key_object = match &key_value {
                    Value::Object(object) => object.clone(),
                    _ => {
                        return Err(OdooError::internal(
                            "_get_line_batch_key did not return a dict",
                        ));
                    }
                };
                let batch_key = batch_key_of(&key_object)?;
                let index = match batch_index.get(&batch_key) {
                    Some(&index) => index,
                    None => {
                        let index = batches.len();
                        batches.push((
                            batch_key.clone(),
                            BatchAcc { payment_values: key_object.clone(), lines: Vec::new() },
                        ));
                        batch_index.insert(batch_key.clone(), index);
                        index
                    }
                };
                batches[index].1.lines.push(line.id()?);
                // banks_per_partner[batch_key['partner_id']]['inbound' if line.balance > 0.0 else 'outbound'].add(...)
                let balance = line.get("balance").await?.to_f64().unwrap_or(0.0);
                let bank_value = key_object.get("partner_bank_id").cloned().unwrap_or(Value::Bool(false));
                let sides = banks_per_partner.entry(batch_key.partner_id).or_default();
                let side = if balance > 0.0 { &mut sides.0 } else { &mut sides.1 };
                if !side.contains(&bank_value) {
                    side.push(bank_value);
                }
            }

            let partner_unique_inbound: HashSet<Option<i64>> = banks_per_partner
                .iter()
                .filter(|(_, (inbound, _))| inbound.len() == 1)
                .map(|(partner, _)| *partner)
                .collect();
            let partner_unique_outbound: HashSet<Option<i64>> = banks_per_partner
                .iter()
                .filter(|(_, (_, outbound))| outbound.len() == 1)
                .map(|(partner, _)| *partner)
                .collect();

            // Compute 'payment_type'.
            let mut seen_keys: HashSet<BatchKey> = HashSet::new();
            let mut batch_vals: Vec<(Object, Vec<Id>)> = Vec::new();
            for index in 0..batches.len() {
                let key = batches[index].0.clone();
                if seen_keys.contains(&key) {
                    continue;
                }
                let mut payment_values = batches[index].1.payment_values.clone();
                let mut lines_ids = batches[index].1.lines.clone();
                let merge = partner_unique_inbound.contains(&key.partner_id)
                    && partner_unique_outbound.contains(&key.partner_id);
                if merge {
                    for other in &batches[index + 1..] {
                        if seen_keys.contains(&other.0) {
                            continue;
                        }
                        if payment_values_equal_except(&payment_values, &other.1.payment_values) {
                            // add the lines in this batch and mark as seen
                            lines_ids.extend(other.1.lines.iter().cloned());
                            seen_keys.insert(other.0.clone());
                        }
                    }
                }
                let merged_lines = wizard.model("account.move.line").browse(lines_ids.clone());
                let balance = sum_mapped(&merged_lines, "balance").await?;
                let payment_type = if balance > 0.0 { "inbound" } else { "outbound" };
                if merge {
                    let partner_banks = banks_per_partner.get(&key.partner_id);
                    let side = if payment_type == "inbound" {
                        partner_banks.map(|(inbound, _)| inbound.clone())
                    } else {
                        partner_banks.map(|(_, outbound)| outbound.clone())
                    }
                    .unwrap_or_default();
                    let partner_bank = side.first().cloned().ok_or_else(|| {
                        OdooError::internal("merged batch: no partner bank for the payment type")
                    })?;
                    payment_values.insert("partner_bank_id".to_string(), partner_bank);
                    batches[index].1.lines = lines_ids.clone();
                }
                payment_values.insert("payment_type".to_string(), v!(payment_type));
                batch_vals.push((payment_values, lines_ids));
            }

            // batch['lines'] = batch['lines'].ids — the Json field stores ids.
            let mut serialized = Vec::with_capacity(batch_vals.len());
            for (payment_values, line_ids) in batch_vals {
                let mut object = Object::new();
                object.insert(
                    "lines".to_string(),
                    Value::from_vec(line_ids.iter().map(Id::to_value)),
                );
                object.insert("payment_values".to_string(), Value::Object(payment_values));
                serialized.push(Value::Object(object));
            }
            wizard.set("batches", Value::from_vec(serialized)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_trust_values(self)` (account_payment_register.py:418).
    pub async fn _compute_trust_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let batches = get_batches(&wizard).await?;
            let mut untrusted_payments_count: i64 = 0;
            let mut untrusted_accounts = wizard.model("res.partner.bank");
            let mut missing_account_partners = wizard.model("res.partner");

            let mut total_payment_count = batches.len() as i64;
            // Python computes `_get_total_amounts_to_pay` only when the payments
            // are not grouped; the `elif` branch below reads it only in that case.
            let mut total_amount_values: Option<TotalAmounts> = None;
            if !wizard.get("group_payment").await?.is_truthy() {
                let values = total_amounts_to_pay(&wizard, &batches).await?;
                total_payment_count = values.lines.len() as i64;
                total_amount_values = Some(values);
            }

            // Validate batches; if require_partner_bank_account and the account isn't setup and trusted, we do not allow the payment
            for batch in &batches {
                // Use the currently selected partner_bank_id if in edit mode, otherwise use batch account
                let wizard_bank = wizard.recs("partner_bank_id").await?;
                let batch_account = if wizard_bank.is_empty() {
                    ret_records(
                        wizard
                            .call(
                                "_get_batch_account",
                                &[batches_value_of(std::slice::from_ref(batch))?],
                                &Object::new(),
                            )
                            .await?,
                        "_get_batch_account",
                    )?
                } else {
                    wizard_bank
                };
                if wizard.get("require_partner_bank_account").await?.is_truthy() {
                    if batch_account.is_empty() {
                        // Python `missing_account_partners += ...`: concatenation
                        missing_account_partners =
                            missing_account_partners.concat_one(&batch.lines.recs("partner_id").await?)?;
                    } else if !batch_account.get("allow_out_payment").await?.is_truthy() {
                        if wizard.get("group_payment").await?.is_truthy() {
                            untrusted_payments_count += 1;
                        } else {
                            let total_lines = total_amount_values
                                .as_ref()
                                .ok_or_else(|| {
                                    OdooError::internal(
                                        "_compute_trust_values: the total amounts are required when the payments are not grouped",
                                    )
                                })?
                                .lines
                                .clone();
                            let untrusted = batch
                                .lines
                                .filtered(|line| {
                                    let total_lines = total_lines.clone();
                                    Box::pin(async move { Ok(total_lines.contains(&line)?) })
                                })
                                .await?;
                            untrusted_payments_count += untrusted.len() as i64;
                        }
                        untrusted_accounts = untrusted_accounts.union_one(&batch_account)?;
                    }
                }
            }

            let mut values = Object::new();
            values.insert("total_payments_amount".to_string(), Value::Int(total_payment_count));
            values.insert("untrusted_payments_count".to_string(), Value::Int(untrusted_payments_count));
            values.insert(
                "untrusted_bank_ids".to_string(),
                if untrusted_accounts.is_empty() {
                    Value::Bool(false)
                } else {
                    Value::from_vec(ids_list_value_of(&untrusted_accounts))
                },
            );
            values.insert(
                "missing_account_partners".to_string(),
                if missing_account_partners.is_empty() {
                    Value::Bool(false)
                } else {
                    Value::from_vec(ids_list_value_of(&missing_account_partners))
                },
            );
            wizard.update(values).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_from_lines(self)` (account_payment_register.py:449): load
    /// initial values from the account.moves passed through the context.
    pub async fn _compute_from_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let batches = get_batches(&wizard).await?;
            let batch_result = batches
                .first()
                .ok_or_else(|| OdooError::internal("_compute_from_lines: the wizard has no batch"))?;
            let wizard_values_from_batch = ret_object(
                wizard
                    .call(
                        "_get_wizard_values_from_batch",
                        &[batches_value_of(std::slice::from_ref(batch_result))?],
                        &Object::new(),
                    )
                    .await?,
                "_get_wizard_values_from_batch",
            )?;

            if batches.len() == 1 {
                // == Single batch to be mounted on the view ==
                wizard.update(wizard_values_from_batch).await?;
                wizard.set("can_edit_wizard", Value::Bool(true)).await?;
            } else {
                // == Multiple batches: The wizard is not editable ==
                let lines =
                    wizard.model("account.move.line").union(batches.iter().map(|batch| batch.lines.clone()))?;
                let sibling = ret_bool(
                    wizard
                        .call("_from_sibling_companies", &[rec_ids_value_of(&lines)?], &Object::new())
                        .await?,
                    "_from_sibling_companies",
                )?;
                let companies = lines.recs("company_id").await?;
                let company = if sibling {
                    companies.recs("root_id").await?
                } else {
                    min_by_parent_chain(&companies, false).await?
                };
                let mut values = Object::new();
                values.insert("company_id".to_string(), m2o_id_value(&company));
                values.insert("partner_id".to_string(), Value::Bool(false));
                values.insert("partner_type".to_string(), Value::Bool(false));
                values.insert(
                    "payment_type".to_string(),
                    wizard_values_from_batch.get("payment_type").cloned().unwrap_or(Value::Bool(false)),
                );
                values.insert("source_currency_id".to_string(), Value::Bool(false));
                values.insert("source_amount".to_string(), Value::Bool(false));
                values.insert("source_amount_currency".to_string(), Value::Bool(false));
                wizard.update(values).await?;

                wizard.set("can_edit_wizard", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_can_group_payments(self)` (account_payment_register.py:478).
    pub async fn _compute_can_group_payments(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let batches = get_batches(&wizard).await?;
            let can_group_payments = if batches.len() == 1 {
                let lines = batches[0].lines.clone();
                let moves = lines.recs("move_id").await?;
                let single_invoice = moves.len() == 1
                    && ret_bool(
                        moves
                            .at(0)?
                            .call("is_invoice", &[], &vals! {"include_receipts": true})
                            .await?,
                        "move.is_invoice",
                    )?;
                lines.len() != 1 && !single_invoice
            } else {
                let total_amounts_to_pay = total_amounts_to_pay(&wizard, &batches).await?;
                // any(len(batch['lines'].filtered(lambda line: line in total['lines'])) != 1 ...)
                let mut any = false;
                for batch_result in &batches {
                    let total_lines = total_amounts_to_pay.lines.clone();
                    let filtered = batch_result
                        .lines
                        .filtered(|line| {
                            let total_lines = total_lines.clone();
                            Box::pin(async move { Ok(total_lines.contains(&line)?) })
                        })
                        .await?;
                    if filtered.len() != 1 {
                        any = true;
                        break;
                    }
                }
                any
            };
            wizard.set("can_group_payments", Value::from(can_group_payments)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_communication(self)` (account_payment_register.py:494).
    ///
    /// The communication can't be computed in '_compute_from_lines' because
    /// it's a compute editable field and then, should be computed in a separated method.
    pub async fn _compute_communication(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            // `wizard.can_edit_wizard and wizard.installments_mode == 'full' or wizard.custom_user_amount`
            let use_line_ids = (wizard.get("can_edit_wizard").await?.is_truthy()
                && wizard.get("installments_mode").await? == v!("full"))
                || wizard.get("custom_user_amount").await?.is_truthy();
            let lines = if use_line_ids {
                wizard.recs("line_ids").await?
            } else {
                let batches = get_batches(&wizard).await?;
                total_amounts_to_pay(&wizard, &batches).await?.lines
            };
            let communication = ret_value(
                wizard.call("_get_communication", &[rec_ids_value_of(&lines)?], &Object::new()).await?,
                "_get_communication",
            )?;
            wizard.set("communication", communication).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_group_payment(self)` (account_payment_register.py:506).
    pub async fn _compute_group_payment(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let group_payment = if wizard.get("can_edit_wizard").await?.is_truthy() {
                let batches = get_batches(&wizard).await?;
                let lines = batches
                    .first()
                    .ok_or_else(|| OdooError::internal("_compute_group_payment: the wizard has no batch"))?
                    .lines
                    .clone();
                lines.recs("move_id").await?.len() == 1
            } else {
                false
            };
            wizard.set("group_payment", Value::from(group_payment)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_currency_id(self)` (account_payment_register.py:515).
    pub async fn _compute_currency_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let move_currencies = wizard
                .recs("line_ids")
                .await?
                .recs("move_id")
                .await?
                .recs("currency_id")
                .await?;
            let shared_currency = if move_currencies.len() == 1 {
                move_currencies
            } else {
                wizard.recs("company_id").await?.recs("currency_id").await?
            };
            // wizard.journal_id.currency_id or wizard.source_currency_id or shared_currency
            let journal_currency = wizard.recs("journal_id").await?.recs("currency_id").await?;
            let source_currency = wizard.recs("source_currency_id").await?;
            let currency = if !journal_currency.is_empty() {
                journal_currency
            } else if !source_currency.is_empty() {
                source_currency
            } else {
                shared_currency
            };
            wizard.set("currency_id", m2o_id_value(&currency)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_available_journal_ids(self)` (account_payment_register.py:522).
    pub async fn _compute_available_journal_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let mut available_journals = wizard.model("account.journal");
            for batch in get_batches(&wizard).await? {
                let batch_journals = ret_records(
                    wizard
                        .call(
                            "_get_batch_available_journals",
                            &[batches_value_of(std::slice::from_ref(&batch))?],
                            &Object::new(),
                        )
                        .await?,
                    "_get_batch_available_journals",
                )?;
                available_journals = available_journals.union_one(&batch_journals)?;
            }
            // [Command.set(available_journals.ids)]
            wizard
                .set(
                    "available_journal_ids",
                    Value::from_vec(vec![command_set(available_journals.int_ids()?)]),
                )
                .await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_journal_id(self)` (account_payment_register.py:530).
    pub async fn _compute_journal_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let journal_id = wizard.recs("journal_id").await?;
            if !journal_id.is_empty() && wizard.recs("available_journal_ids").await?.contains(&journal_id)? {
                continue;
            }
            let move_payment_method_lines = wizard
                .recs("line_ids")
                .await?
                .recs("move_id")
                .await?
                .recs("preferred_payment_method_line_id")
                .await?;
            if !move_payment_method_lines.is_empty() && move_payment_method_lines.len() == 1 {
                wizard
                    .set(
                        "journal_id",
                        m2o_id_value(&move_payment_method_lines.recs("journal_id").await?),
                    )
                    .await?;
            } else if wizard.get("can_edit_wizard").await?.is_truthy() {
                let batches = get_batches(&wizard).await?;
                let batch = batches
                    .first()
                    .ok_or_else(|| OdooError::internal("_compute_journal_id: the wizard has no batch"))?;
                let journal = ret_records(
                    wizard
                        .call(
                            "_get_batch_journal",
                            &[batches_value_of(std::slice::from_ref(batch))?],
                            &Object::new(),
                        )
                        .await?,
                    "_get_batch_journal",
                )?;
                wizard.set("journal_id", m2o_id_value(&journal)).await?;
            } else {
                let company = wizard.recs("company_id").await?;
                let check_domain = ret_value(
                    wizard
                        .model("account.journal")
                        .call("_check_company_domain", &[rec_ids_value_of(&company)?], &Object::new())
                        .await?,
                    "account.journal._check_company_domain",
                )?;
                // Python reads `self.available_journal_ids` here (the whole
                // compute recordset, like the port's `recs`)
                let available_journal_ids = recs.recs("available_journal_ids").await?;
                let empty = Vec::new();
                let mut domain = check_domain.as_slice().unwrap_or(&empty).to_vec();
                domain.push(v!(["type", "in", v!(["bank", "cash", "credit"])]));
                domain.push(v!(["id", "in", Value::from_vec(ids_list_value_of(&available_journal_ids))]));
                let journal =
                    wizard.model("account.journal").search(&Value::from_vec(domain), 0, Some(1), None).await?;
                wizard.set("journal_id", m2o_id_value(&journal)).await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_available_partner_bank_ids(self)` (account_payment_register.py:548).
    pub async fn _compute_available_partner_bank_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            if wizard.get("can_edit_wizard").await?.is_truthy() {
                let batches = get_batches(&wizard).await?;
                let batch = batches
                    .first()
                    .ok_or_else(|| {
                        OdooError::internal("_compute_available_partner_bank_ids: the wizard has no batch")
                    })?;
                let journal = wizard.recs("journal_id").await?;
                let banks = ret_records(
                    wizard
                        .call(
                            "_get_batch_available_partner_banks",
                            &[batches_value_of(std::slice::from_ref(&batch))?, rec_ids_value_of(&journal)?],
                            &Object::new(),
                        )
                        .await?,
                    "_get_batch_available_partner_banks",
                )?;
                wizard.set("available_partner_bank_ids", rec_ids_value_of(&banks)?).await?;
            } else {
                wizard.set("available_partner_bank_ids", Value::Null).await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_partner_bank_id(self)` (account_payment_register.py:557).
    pub async fn _compute_partner_bank_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            if wizard.get("can_edit_wizard").await?.is_truthy() {
                let batches = get_batches(&wizard).await?;
                let batch = batches
                    .first()
                    .ok_or_else(|| OdooError::internal("_compute_partner_bank_id: the wizard has no batch"))?;
                let partner_bank_id = pv(&batch.payment_values, "partner_bank_id");
                let available_partner_banks = wizard.recs("available_partner_bank_ids").await?.origin();
                if partner_bank_id.is_truthy()
                    && available_partner_banks.ids().iter().any(|id| id.to_value().py_eq(&partner_bank_id))
                {
                    wizard
                        .set(
                            "partner_bank_id",
                            m2o_id_value(&wizard.model("res.partner.bank").browse(ids_of_value(&partner_bank_id))),
                        )
                        .await?;
                } else {
                    wizard
                        .set("partner_bank_id", m2o_id_value(&available_partner_banks.slice(0, Some(1))))
                        .await?;
                }
            } else {
                wizard.set("partner_bank_id", Value::Null).await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_payment_method_line_fields(self)` (account_payment_register.py:571).
    pub async fn _compute_payment_method_line_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let journal = wizard.recs("journal_id").await?;
            let available = if !journal.is_empty() {
                ret_records(
                    journal
                        .call("_get_available_payment_method_lines", &[wizard.get("payment_type").await?], &Object::new())
                        .await?,
                    "journal._get_available_payment_method_lines",
                )?
            } else {
                wizard.model("account.payment.method.line")
            };
            wizard.set("available_payment_method_line_ids", rec_ids_value_of(&available)?).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_hide_payment_method(self)` (account_payment_register.py:579).
    pub async fn _compute_hide_payment_method(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let available = wizard.recs("available_payment_method_line_ids").await?;
            wizard.set("hide_payment_method", Value::from(available.len() <= 1)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_payment_method_line_id(self)` (account_payment_register.py:584).
    pub async fn _compute_payment_method_line_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let journal = wizard.recs("journal_id").await?;
            let available = if !journal.is_empty() {
                Some(ret_records(
                    journal
                        .call("_get_available_payment_method_lines", &[wizard.get("payment_type").await?], &Object::new())
                        .await?,
                    "journal._get_available_payment_method_lines",
                )?)
            } else {
                None
            };

            if let Some(available) = &available {
                let current = wizard.recs("payment_method_line_id").await?;
                if !current.is_empty() && available.contains(&current)? {
                    continue;
                }
            }

            match available {
                Some(available) if !available.is_empty() => {
                    // Select the first available one by default.
                    let move_payment_method_lines = wizard
                        .recs("line_ids")
                        .await?
                        .recs("move_id")
                        .await?
                        .recs("preferred_payment_method_line_id")
                        .await?;
                    let preferred_id = move_payment_method_lines.ids().first().cloned();
                    if move_payment_method_lines.len() == 1
                        && preferred_id
                            .as_ref()
                            .is_some_and(|id| available.ids().iter().any(|other| other == id))
                    {
                        wizard.set("payment_method_line_id", m2o_id_value(&move_payment_method_lines)).await?;
                    } else {
                        wizard.set("payment_method_line_id", m2o_id_value(&available.at(0)?.origin())).await?;
                    }
                }
                _ => wizard.set("payment_method_line_id", Value::Bool(false)).await?,
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_show_require_partner_bank(self)` (account_payment_register.py:605):
    /// computes if the destination bank account must be displayed in the payment
    /// form view. By default, it won't be displayed but some modules might change
    /// that, depending on the payment type.
    pub async fn _compute_show_require_partner_bank(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let journal = wizard.recs("journal_id").await?;
            let journal_type = journal.get("type").await?;
            let code = wizard.recs("payment_method_line_id").await?.get("code").await?;
            let show_partner_bank_account = if journal_type == v!("cash") {
                false
            } else {
                code_in(&code, &super::payment_method_codes(&wizard, "_get_method_codes_using_bank_account").await?)
            };
            wizard.set("show_partner_bank_account", Value::from(show_partner_bank_account)).await?;
            wizard
                .set(
                    "require_partner_bank_account",
                    Value::from(code_in(
                        &code,
                        &super::payment_method_codes(&wizard, "_get_method_codes_needing_bank_account").await?,
                    )),
                )
                .await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_actionable_errors(self)` (account_payment_register.py:616).
    pub async fn _compute_actionable_errors(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let mut actionable_errors = Object::new();
            let unreconciled_matched_payments = wizard
                .recs("line_ids")
                .await?
                .recs("move_id")
                .await?
                .recs("reconciled_payment_ids")
                .await?
                .filtered(|payment| {
                    Box::pin(async move {
                        Ok(!payment.get("is_reconciled").await?.is_truthy()
                            && !payment.get("is_matched").await?.is_truthy()
                            && payment.get("state").await? == v!("paid"))
                    })
                })
                .await?;
            if !unreconciled_matched_payments.is_empty() {
                let amount = wizard.get("unreconciled_paid_amount").await?.to_f64().unwrap_or(0.0);
                let symbol = wizard.recs("currency_id").await?.get("symbol").await?;
                // self.env._("%(amount).2f %(currency)s already paid.", ...)
                let mut entry = Object::new();
                entry.insert(
                    "message".to_string(),
                    Value::from(format!("{:.2} {} already paid.", amount, symbol)),
                );
                entry.insert("action_text".to_string(), v!("View payments"));
                entry.insert(
                    "action".to_string(),
                    ret_value(
                        unreconciled_matched_payments
                            .call("_get_records_action", &[], &vals! {"name": v!("Payments")})
                            .await?,
                        "payments._get_records_action",
                    )?,
                );
                entry.insert("level".to_string(), v!("info"));
                actionable_errors.insert("unreconciled_matched_payments".to_string(), Value::Object(entry));
            }
            wizard.set("actionable_errors", Value::Object(actionable_errors)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_qr_code(self)` (account_payment_register.py:912).
    pub async fn _compute_qr_code(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for pay in recs.iter() {
            let mut qr_html = Value::Bool(false);
            let partner_bank = pay.recs("partner_bank_id").await?;
            let payment_method_code = pay.recs("payment_method_line_id").await?.get("code").await?;
            let payment_type = pay.get("payment_type").await?;
            let amount = pay.get("amount").await?;
            let currency = pay.recs("currency_id").await?;
            if !partner_bank.is_empty()
                && partner_bank.get("allow_out_payment").await?.is_truthy()
                && payment_method_code == v!("manual")
                && payment_type == v!("outbound")
                && amount.is_truthy()
                && !currency.is_empty()
            {
                let communication = pay.get("communication").await?;
                let kwargs = vals! {
                    "amount": amount,
                    "free_communication": communication.clone(),
                    "structured_communication": communication,
                    "currency": m2o_id_value(&currency),
                    "debtor_partner": rec_ids_value_of(&pay.recs("partner_id").await?)?,
                };
                let b64_qr = ret_value(
                    partner_bank.call("build_qr_code_base64", &[], &kwargs).await?,
                    "partner_bank.build_qr_code_base64",
                )?;
                if b64_qr.is_truthy() {
                    qr_html = Value::from(format!(
                        "
                        <img class=\"border border-dark rounded\" src=\"{b64_qr}\"/>
                        <br/>
                        <strong>{}</strong>
                    ",
                        "Scan me with your banking app.",
                    ));
                }
            }
            pay.set("qr_code", qr_html).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_duplicate_moves(self)` (account_payment_register.py:937).
    pub async fn _compute_duplicate_moves(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let duplicates = if wizard.get("can_edit_wizard").await?.is_truthy() {
                let duplicates_value = ret_value(
                    wizard.call("_fetch_duplicate_reference", &[], &Object::new()).await?,
                    "_fetch_duplicate_reference",
                )?;
                super::duplicate_entry(recs, &duplicates_value)?
            } else {
                wizard.model("account.payment")
            };
            wizard.set("duplicate_payment_ids", rec_ids_value_of(&duplicates)?).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_is_register_payment_on_draft(self)` (account_payment_register.py:945).
    pub async fn _compute_is_register_payment_on_draft(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let mut on_draft = false;
            for line in wizard.recs("line_ids").await?.iter() {
                if line.get("parent_state").await? == v!("draft") {
                    on_draft = true;
                    break;
                }
            }
            wizard.set("is_register_payment_on_draft", Value::from(on_draft)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_unreconciled_paid_amount(self)` (account_payment_register.py:950).
    pub async fn _compute_unreconciled_paid_amount(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let paid_payments = wizard
                .recs("line_ids")
                .await?
                .recs("move_id")
                .await?
                .recs("reconciled_payment_ids")
                .await?
                .filtered(|payment| {
                    Box::pin(async move {
                        Ok(!payment.get("is_reconciled").await?.is_truthy()
                            && !payment.get("is_matched").await?.is_truthy()
                            && payment.get("state").await? == v!("paid"))
                    })
                })
                .await?;
            let wizard_currency = wizard.recs("currency_id").await?;
            let wizard_company = wizard.recs("company_id").await?;
            let mut unreconciled_paid_amount = 0.0f64;
            for payment in paid_payments.iter() {
                let currency = payment.recs("currency_id").await?;
                let amount = payment
                    .get("amount")
                    .await?
                    .to_f64()
                    .ok_or_else(|| OdooError::internal("payment amount is not a float"))?;
                let date = payment.get("date").await?;
                unreconciled_paid_amount +=
                    super::currency_convert(&currency, amount, &wizard_currency, Some(&wizard_company), &date)
                        .await?;
            }
            wizard.set("unreconciled_paid_amount", Value::from(unreconciled_paid_amount)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_exchange_rate(self)` (account_payment_register.py:970).
    pub async fn _compute_exchange_rate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let company_currency = wizard.recs("company_currency_id").await?;
            let currency = wizard.recs("currency_id").await?;
            let source_currency = wizard.recs("source_currency_id").await?;
            let target_currency = if currency != company_currency { currency.clone() } else { source_currency };
            let exchange_rate = if target_currency != company_currency {
                let kwargs = vals! {
                    "from_currency": m2o_id_value(&company_currency),
                    "to_currency": m2o_id_value(&target_currency),
                    "company": m2o_id_value(&wizard.recs("company_id").await?),
                    "date": wizard.get("payment_date").await?,
                };
                ret_value(
                    wizard.model("res.currency").call("_get_conversion_rate", &[], &kwargs).await?,
                    "res.currency._get_conversion_rate",
                )?
                .to_f64()
                .ok_or_else(|| OdooError::internal("res.currency._get_conversion_rate did not return a float"))?
            } else {
                1.0
            };
            wizard.set("exchange_rate", Value::from(exchange_rate)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_writeoff_is_exchange_account(self)` (account_payment_register.py:885).
    pub async fn _compute_writeoff_is_exchange_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let writeoff_account_id = wizard.recs("writeoff_account_id").await?;
            let company = wizard.recs("company_id").await?;
            let writeoff_is_exchange_account = wizard.get("can_edit_wizard").await?.is_truthy()
                && wizard.get("payment_difference_handling").await? == v!("reconcile")
                && wizard.recs("currency_id").await? != wizard.recs("source_currency_id").await?
                && !writeoff_account_id.is_empty()
                // wizard.writeoff_account_id in (company.expense_currency_exchange_account_id,
                //                                 company.income_currency_exchange_account_id)
                && (writeoff_account_id == company.recs("expense_currency_exchange_account_id").await?
                    || writeoff_account_id == company.recs("income_currency_exchange_account_id").await?);
            wizard.set("writeoff_is_exchange_account", Value::from(writeoff_is_exchange_account)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_payment_difference_handling(self)` (account_payment_register.py:899).
    pub async fn _compute_payment_difference_handling(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            if wizard.get("can_edit_wizard").await?.is_truthy() {
                let handling = if wizard.get("early_payment_discount_mode").await?.is_truthy() {
                    v!("reconcile")
                } else {
                    v!("open")
                };
                wizard.set("payment_difference_handling", handling).await?;
            } else {
                wizard.set("payment_difference_handling", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_hide_writeoff_section(self)` (account_payment_register.py:907).
    pub async fn _compute_hide_writeoff_section(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let hide_writeoff_section = wizard.get("early_payment_discount_mode").await?.is_truthy();
            wizard.set("hide_writeoff_section", Value::from(hide_writeoff_section)).await?;
        }
        Ok(Ret::None)
    }
}
