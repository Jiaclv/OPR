//! Port of `odoo/addons/account/models/account_payment.py` lines 964-1190:
//! the LOW-LEVEL METHODS of `AccountPayment` (`create`, `_get_outstanding_account`,
//! `write`, `unlink`, `copy_data`, `_message_mail_after_hook`) and the
//! SYNCHRONIZATION section (`_synchronize_to_moves`,
//! `_get_trigger_fields_to_synchronize`, `_generate_journal_entry`,
//! `_generate_move_vals`, `_get_payment_receipt_report_values`)
//! (unit account-mdl-account_payment).

use odoo::prelude::*;

use odoo_orm::fields::field_key;
use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;

use super::helpers::{seek_for_lines_impl, sum_of};
use super::{ids_list_value_of, into_recs, into_value, ids_of_value, m2o_id_value, ret_records, ret_value};

/// The `vals_list` argument of a `@api.model_create_multi` method: a list of
/// dicts (a single dict for backward compatibility, as in Python).
fn vals_list_of(value: &Value) -> OdooResult<Vec<Object>> {
    match value {
        Value::Object(_) => Ok(vec![Object::from_value(value)?]),
        Value::Null => Ok(Vec::new()),
        _ => {
            let items = Vec::<Value>::from_value(value)?;
            let mut vals_list = Vec::with_capacity(items.len());
            for item in &items {
                vals_list.push(Object::from_value(item)?);
            }
            Ok(vals_list)
        }
    }
}

// ---------------------------------------------------------------------------
// LOW-LEVEL METHODS (account_payment.py:964-1065).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `create(self, vals_list)` (account_payment.py:965) —
    /// `@api.model_create_multi`. OVERRIDE.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list_value: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        let mut vals_list = vals_list_of(&vals_list_value)?;
        // OVERRIDE
        let mut write_off_line_vals_list = Vec::with_capacity(vals_list.len());
        let mut force_balance_vals_list = Vec::with_capacity(vals_list.len());
        let mut linecomplete_line_vals_list = Vec::with_capacity(vals_list.len());

        for vals in vals_list.iter_mut() {
            // Hack to add a custom write-off line.
            write_off_line_vals_list.push(vals.shift_remove("write_off_line_vals").unwrap_or(Value::Null));
            // Hack to force a custom balance.
            force_balance_vals_list.push(vals.shift_remove("force_balance").unwrap_or(Value::Null));
            // Hack to add a custom line.
            linecomplete_line_vals_list.push(vals.shift_remove("line_ids").unwrap_or(Value::Null));
        }

        let super_args = [Value::from_vec(
            vals_list.iter().map(|vals| Value::Object(vals.clone())).collect::<Vec<_>>(),
        )];
        let payments = ret_records(cx.call_super(recs, &super_args, kwargs).await?, "create")?;

        // Outstanding account should be set on the payment in community edition to force the generation of journal entries on the payment
        // This is required because no reconciliation is possible in community, which would prevent the user to reconcile the bank statement with the invoice
        let accounting_installed = into_value(
            recs.model("account.move").call("_get_invoice_in_payment_state", &[], &Object::new()).await?,
        ) == v!("in_payment");

        for (i, pay) in payments.iter().enumerate() {
            let vals = vals_list
                .get(i)
                .ok_or_else(|| OdooError::internal("create returned more records than values given"))?;
            if (!accounting_installed && pay.recs("outstanding_account_id").await?.is_empty())
                || recs.env().context().get("force_payment_move").is_some_and(Value::is_truthy)
            {
                let payment_type = pay.get("payment_type").await?;
                let outstanding_account = ret_records(
                    pay.call("_get_outstanding_account", &[payment_type], &Object::new()).await?,
                    "_get_outstanding_account",
                )?;
                pay.set("outstanding_account_id", m2o_id_value(&outstanding_account)).await?;
            }

            if !write_off_line_vals_list[i].is_null()
                || !force_balance_vals_list[i].is_null()
                || !linecomplete_line_vals_list[i].is_null()
            {
                let generate_kwargs = vals! {
                    "write_off_line_vals": write_off_line_vals_list[i].clone(),
                    "force_balance": force_balance_vals_list[i].clone(),
                    "line_ids": linecomplete_line_vals_list[i].clone(),
                };
                pay.call("_generate_journal_entry", &[], &generate_kwargs).await?;
                // propagate the related fields to the move as it is being created after the payment
                let class = recs.class();
                let mut move_vals = Object::new();
                for (fname, value) in vals.iter() {
                    let field = class.get_field(fname)?;
                    let related = field.related.clone().unwrap_or_default();
                    if !related.is_empty() && related.split('.').next() == Some("move_id") {
                        move_vals.insert(fname.clone(), value.clone());
                    }
                }
                if !move_vals.is_empty() {
                    pay.recs("move_id").await?.write(move_vals).await?;
                }
            }
        }
        Ok(Ret::Records(payments))
    }
}

odoo_orm::method! {
    /// `_get_outstanding_account(self, payment_type)` (account_payment.py:1012).
    pub async fn _get_outstanding_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let payment_type: String = p.get("payment_type", String::new())?;
        p.done()?;
        let account_ref = if payment_type == "inbound" {
            "account_journal_payment_debit_account_id"
        } else {
            "account_journal_payment_credit_account_id"
        };
        let company = recs.recs("company_id").await?;
        let root_id = company.recs("root_id").await?;
        let chart_template = recs
            .with_context(vals! {"allowed_company_ids": Value::from_vec(ids_list_value_of(&root_id))})
            .model("account.chart.template");
        let referenced = into_recs(
            chart_template.call("ref", &[v!(account_ref), v!(false)], &Object::new()).await?,
            &recs.model("account.account"),
        )?;
        let outstanding_account = if referenced.is_empty() {
            company.recs("transfer_account_id").await?
        } else {
            referenced
        };
        if outstanding_account.is_empty() {
            return Err(OdooError::user("No outstanding account could be found to make the payment"));
        }
        Ok(Ret::Records(outstanding_account))
    }
}

odoo_orm::method! {
    /// `write(self, vals)` (account_payment.py:1023).
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_value: Value = p.get("vals", Value::Null)?;
        p.done()?;
        let vals = Object::from_value(&vals_value)?;
        let state = vals.get("state").cloned().unwrap_or(Value::Bool(false));
        let move_id = vals.get("move_id").cloned().unwrap_or(Value::Bool(false));
        if (state == v!("paid") || state == v!("reconciled")) && !move_id.is_truthy() {
            let without_move = recs
                .filtered(|pay| Box::pin(async move { Ok(pay.recs("move_id").await?.is_empty()) }))
                .await?;
            without_move.call("_generate_journal_entry", &[], &Object::new()).await?;
            let moves = recs.recs("move_id").await?;
            let draft_moves = moves
                .filtered(|m| Box::pin(async move { Ok(m.get("state").await? == v!("draft")) }))
                .await?;
            draft_moves.call("action_post", &[], &Object::new()).await?;
        }

        cx.call_super(recs, &[vals_value.clone()], kwargs).await?;
        if !recs.recs("move_id").await?.is_empty() {
            let changed_fields = Value::from_vec(vals.keys().map(|key| Value::from(key.as_str())).collect::<Vec<_>>());
            recs.call("_synchronize_to_moves", &[changed_fields], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `unlink(self)` (account_payment.py:1033).
    pub async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let moves = recs.recs("move_id").await?;
        let not_draft = moves
            .filtered(|m| Box::pin(async move { Ok(m.get("state").await? != v!("draft")) }))
            .await?;
        not_draft.call("button_draft", &[], &Object::new()).await?;
        moves.unlink().await?;

        let linked_invoices = recs.recs("reconciled_invoice_ids").await?;
        cx.call_super(recs, args, kwargs).await?;
        recs.env().add_to_compute(&field_key("account.move", "payment_state"), &linked_invoices)?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `copy_data(self, default=None)` (account_payment.py:1047).
    pub async fn copy_data(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let default: Option<Object> = p.opt("default")?;
        p.done()?;
        let default = default.unwrap_or_default();
        let super_args = [Value::Object(default)];
        let vals_list_value = ret_value(cx.call_super(recs, &super_args, kwargs).await?, "copy_data")?;
        let mut vals_list: Vec<Value> = vals_list_value.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
        for (payment, vals_value) in recs.iter().zip(vals_list.iter_mut()) {
            let journal_id = m2o_id_value(&payment.recs("journal_id").await?);
            let payment_method_line_id = m2o_id_value(&payment.recs("payment_method_line_id").await?);
            // Python: `vals.update({'journal_id': ..., 'payment_method_line_id': ...,
            //                       **(vals or {})})` — the entries already in
            // `vals` win over the two defaults.
            if let Some(vals) = vals_value.as_object_mut() {
                vals.entry("journal_id".to_string()).or_insert(journal_id);
                vals.entry("payment_method_line_id".to_string()).or_insert(payment_method_line_id);
            }
        }
        Ok(Ret::Value(Value::from_vec(vals_list)))
    }
}

odoo_orm::method! {
    /// `_message_mail_after_hook(self, mails)` (account_payment.py:1058).
    pub async fn _message_mail_after_hook(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mails_value: Value = p.get("mails", Value::Null)?;
        p.done()?;
        let mails: Vec<Value> = mails_value.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
        for (payment, mail) in recs.iter().zip(mails.iter()) {
            let main_attachment = payment.recs("message_main_attachment_id").await?;
            if main_attachment.is_empty() {
                let mail_rec = recs.model("mail.message").browse(ids_of_value(mail));
                let to_link = mail_rec
                    .recs("attachment_ids")
                    .await?
                    .filtered(|a| Box::pin(async move { Ok(a.get("res_model").await? == v!("mail.message")) }))
                    .await?;
                if !to_link.is_empty() {
                    to_link
                        .write(vals! {
                            "res_model": recs.model_name(),
                            "res_id": payment.id()?.to_value(),
                        })
                        .await?;
                }
            }
        }
        cx.call_super(recs, args, kwargs).await?;
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// SYNCHRONIZATION account.payment -> account.move (account_payment.py:1067).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_synchronize_to_moves(self, changed_fields)` (account_payment.py:1071):
    /// update the account.move regarding the modified account.payment.
    /// :param changed_fields: A list containing all modified fields on
    ///     account.payment.
    pub async fn _synchronize_to_moves(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let changed_fields: Vec<String> = p.get("changed_fields", Vec::new())?;
        p.done()?;
        let trigger_fields = ret_value(
            recs.call("_get_trigger_fields_to_synchronize", &[], &Object::new()).await?,
            "_get_trigger_fields_to_synchronize",
        )?;
        let triggers: Vec<Value> = trigger_fields.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
        if !changed_fields
            .iter()
            .any(|field_name| triggers.iter().any(|trigger| trigger.as_str() == Some(field_name.as_str())))
        {
            return Ok(Ret::None);
        }

        for pay in recs.iter() {
            if pay.recs("move_id").await?.get("state").await? == v!("posted") {
                continue;
            }
            let (liquidity_lines, counterpart_lines, writeoff_lines) = seek_for_lines_impl(&pay).await?;

            if changed_fields.iter().any(|field_name| field_name == "amount") && liquidity_lines.len() > 1 {
                return Err(OdooError::user(
                    "You cannot change the amount of a payment with multiple liquidity lines.",
                ));
            }

            // Make sure to preserve the write-off amount.
            // This allows to create a new payment with custom 'line_ids'.
            let mut write_off_line_vals: Vec<Value> = Vec::new();
            if !liquidity_lines.is_empty() && !counterpart_lines.is_empty() && !writeoff_lines.is_empty() {
                let first = writeoff_lines.at(0)?;
                write_off_line_vals.push(v!({
                    "name": first.get("name").await?,
                    "account_id": m2o_id_value(&first.recs("account_id").await?),
                    "partner_id": m2o_id_value(&first.recs("partner_id").await?),
                    "currency_id": m2o_id_value(&first.recs("currency_id").await?),
                    "amount_currency": sum_of(&writeoff_lines.mapped("amount_currency").await?)?,
                    "balance": sum_of(&writeoff_lines.mapped("balance").await?)?,
                }));
            }
            let line_vals_per_type = ret_value(
                pay.call(
                    "_prepare_move_lines_per_type",
                    &[],
                    &vals! {"write_off_line_vals": Value::from_vec(write_off_line_vals)},
                )
                .await?,
                "_prepare_move_lines_per_type",
            )?;
            let dict_get = |key: &str| -> Vec<Value> {
                line_vals_per_type
                    .get(key)
                    .and_then(Value::as_slice)
                    .map(<[Value]>::to_vec)
                    .unwrap_or_default()
            };
            let mut line_ids_commands: Vec<Value> = Vec::new();

            // Python: `zip_longest(liquidity_lines, liquidity_lines_vals)`
            let liquidity_lines_vals = dict_get("liquidity_lines");
            let pairs = liquidity_lines.len().max(liquidity_lines_vals.len());
            for i in 0..pairs {
                let liquidity_line = liquidity_lines.at(i as i64).ok();
                let newline_val = liquidity_lines_vals.get(i);
                match (liquidity_line.as_ref(), newline_val) {
                    (Some(liquidity_line), Some(newline_val)) => {
                        // Command.update(liquidity_line.id, newline_val)
                        line_ids_commands.push(Value::Tuple(vec![
                            v!(1),
                            liquidity_line.id()?.to_value(),
                            newline_val.clone(),
                        ]));
                    }
                    (None, Some(newline_val)) => {
                        // Command.create(newline_val)
                        line_ids_commands.push(Value::Tuple(vec![v!(0), v!(0), newline_val.clone()]));
                    }
                    (Some(liquidity_line), None) => {
                        // Command.delete(liquidity_line.id)
                        line_ids_commands.push(Value::Tuple(vec![v!(2), liquidity_line.id()?.to_value()]));
                    }
                    (None, None) => {}
                }
            }

            let counterpart_lines_vals = dict_get("counterpart_lines");
            let counterpart_vals = counterpart_lines_vals
                .first()
                .ok_or_else(|| OdooError::internal("counterpart_lines_vals is empty"))?;
            line_ids_commands.push(if !counterpart_lines.is_empty() {
                Value::Tuple(vec![v!(1), counterpart_lines.id()?.to_value(), counterpart_vals.clone()])
            } else {
                Value::Tuple(vec![v!(0), v!(0), counterpart_vals.clone()])
            });

            for line in writeoff_lines.iter() {
                line_ids_commands.push(Value::Tuple(vec![v!(2), line.id()?.to_value()]));
            }
            let mut extra_line_vals = dict_get("write_off_lines");
            extra_line_vals.extend(dict_get("withholding_lines"));
            for extra in extra_line_vals {
                line_ids_commands.push(Value::Tuple(vec![v!(0), v!(0), extra]));
            }
            // Update the existing journal items.
            // If dealing with multiple write-off lines, they are dropped and a new one is generated.
            let mut to_write = Object::new();
            to_write.insert("date".to_string(), pay.get("date").await?);
            to_write.insert(
                "partner_id".to_string(),
                m2o_id_value(&pay.recs("commercial_partner_id").await?),
            );
            to_write.insert("currency_id".to_string(), m2o_id_value(&pay.recs("currency_id").await?));
            to_write.insert("partner_bank_id".to_string(), m2o_id_value(&pay.recs("partner_bank_id").await?));
            to_write.insert("line_ids".to_string(), Value::from_vec(line_ids_commands));
            if changed_fields.iter().any(|field_name| field_name == "journal_id") {
                to_write.insert("name".to_string(), v!("/")); // Set the name to '/' to allow it to be changed
                to_write.insert("journal_id".to_string(), m2o_id_value(&pay.recs("journal_id").await?));
            }
            pay.recs("move_id")
                .await?
                .with_context(vals! {"skip_invoice_sync": true})
                .write(to_write)
                .await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_get_trigger_fields_to_synchronize(self)` (account_payment.py:1139)
    /// — `@api.model`.
    pub async fn _get_trigger_fields_to_synchronize(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::Value(Value::Tuple(vec![
            v!("date"),
            v!("amount"),
            v!("payment_type"),
            v!("partner_type"),
            v!("payment_reference"),
            v!("currency_id"),
            v!("partner_id"),
            v!("destination_account_id"),
            v!("partner_bank_id"),
            v!("journal_id"),
        ])))
    }
}

odoo_orm::method! {
    /// `_generate_journal_entry(self, write_off_line_vals=None, force_balance=None, line_ids=None)`
    /// (account_payment.py:1145).
    pub async fn _generate_journal_entry(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let write_off_line_vals: Option<Value> = p.opt("write_off_line_vals")?;
        let force_balance: Option<f64> = p.opt("force_balance")?;
        let line_ids: Option<Value> = p.opt("line_ids")?;
        p.done()?;
        let need_move = recs
            .filtered(|pay| {
                Box::pin(async move {
                    Ok(pay.recs("move_id").await?.is_empty() && !pay.recs("outstanding_account_id").await?.is_empty())
                })
            })
            .await?;
        // Python: `assert len(self) == 1 or (not write_off_line_vals and not force_balance and not line_ids)`
        if recs.len() > 1 && (write_off_line_vals.is_some() || force_balance.is_some() || line_ids.is_some()) {
            return Err(OdooError::internal(
                "assertion failed: len(self) == 1 or no write-off/balance/line values given",
            ));
        }

        let mut move_vals_list: Vec<Object> = Vec::new();
        for pay in need_move.iter() {
            move_vals_list.push(
                generate_move_vals_impl(&pay, write_off_line_vals.as_ref(), force_balance, line_ids.as_ref()).await?,
            );
        }
        let moves = recs.model("account.move").create(move_vals_list).await?;
        for (pay, move_rec) in need_move.iter().zip(moves.iter()) {
            pay.write(vals! {
                "move_id": m2o_id_value(&move_rec),
                "state": "paid",
            })
            .await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_generate_move_vals(self, write_off_line_vals=None, force_balance=None, line_ids=None)`
    /// (account_payment.py:1157): prepare the values needed to create a move
    /// for self.
    pub async fn _generate_move_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let write_off_line_vals: Option<Value> = p.opt("write_off_line_vals")?;
        let force_balance: Option<f64> = p.opt("force_balance")?;
        let line_ids: Option<Value> = p.opt("line_ids")?;
        p.done()?;
        recs.ensure_one()?;
        Ok(Ret::Value(Value::Object(
            generate_move_vals_impl(recs, write_off_line_vals.as_ref(), force_balance, line_ids.as_ref()).await?,
        )))
    }
}

/// The body of `_generate_move_vals()`.
pub(crate) async fn generate_move_vals_impl(
    recs: &Records,
    write_off_line_vals: Option<&Value>,
    force_balance: Option<f64>,
    line_ids: Option<&Value>,
) -> OdooResult<Object> {
    let line_ids = match line_ids {
        Some(value) if value.is_truthy() => value.clone(),
        _ => {
            let line_vals = ret_value(
                recs.call(
                    "_prepare_move_line_default_vals",
                    &[],
                    &vals! {
                        "write_off_line_vals": write_off_line_vals.cloned().unwrap_or(Value::Null),
                        "force_balance": force_balance.map(Value::from).unwrap_or(Value::Null),
                    },
                )
                .await?,
                "_prepare_move_line_default_vals",
            )?;
            let items = line_vals.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
            // Python: `[Command.create(line_vals) for line_vals in ...]`
            Value::from_vec(
                items
                    .into_iter()
                    .map(|line_vals| Value::Tuple(vec![v!(0), v!(0), line_vals]))
                    .collect::<Vec<_>>(),
            )
        }
    };
    Ok(vals! {
        "move_type": "entry",
        "ref": recs.get("memo").await?,
        "date": recs.get("date").await?,
        "journal_id": m2o_id_value(&recs.recs("journal_id").await?),
        "company_id": m2o_id_value(&recs.recs("company_id").await?),
        "partner_id": m2o_id_value(&recs.recs("commercial_partner_id").await?),
        "currency_id": m2o_id_value(&recs.recs("currency_id").await?),
        "partner_bank_id": m2o_id_value(&recs.recs("partner_bank_id").await?),
        "line_ids": line_ids,
        "origin_payment_id": recs.id()?.to_value(),
    })
}

odoo_orm::method! {
    /// `_get_payment_receipt_report_values(self)` (account_payment.py:1179):
    /// get the extra values when rendering the Payment Receipt PDF report.
    ///
    /// :return: A dictionary:
    ///     * display_invoices: Display the invoices table.
    ///     * display_payment_method: Display the payment method value.
    pub async fn _get_payment_receipt_report_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        Ok(Ret::Value(v!({
            "display_invoices": v!(true),
            "display_payment_method": v!(true),
        })))
    }
}
