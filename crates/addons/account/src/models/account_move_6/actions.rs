//! The public actions of
//! `odoo/addons/account/models/account_move.py` lines 6684-7001 (unit
//! account-mdl-account_move_6): `open_payments`, `open_reconcile_view`,
//! `action_open_exchange_items`, `action_open_business_doc`,
//! `action_update_fpos_values`, `open_created_caba_entries`,
//! `open_adjusting_entries`, `open_adjusting_entry_origin_moves`,
//! `open_journal_items`, `action_open_reversal_moves`,
//! `action_open_reversed_entry`, `action_switch_move_type`,
//! `get_currency_rate`, `refresh_invoice_currency_rate`,
//! `action_register_payment`, `action_force_register_payment`,
//! `action_duplicate`, `action_send_and_print`, `action_invoice_sent`,
//! `action_invoice_download_pdf`, `action_move_download_all`,
//! `action_print_pdf`, `preview_invoice`, `action_reverse`, `action_post`,
//! `_get_moves_requiring_confirmation` and
//! `action_validate_moves_with_confirmation`.

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::fields_temporal::date_context_today;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::util::{
    call_bool, call_value, date_of_value, float_or_zero, id_value, rec_ids_value, recs_of_value,
    ret_object,
};

// ---------------------------------------------------------------------------
// open_payments / open_reconcile_view (account_move.py:6688-6693)
// ---------------------------------------------------------------------------

method! {
    /// `open_payments(self)`: open the payments reconciled with the moves.
    /// (account_move.py:6688)
    pub(crate) async fn open_payments(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let payments = recs.recs("reconciled_payment_ids").await?;
        let action = call_value(&payments, "_get_records_action", &[], &vals! {"name": "Payments"}).await?;
        Ok(action.into())
    }
}

method! {
    /// `open_reconcile_view(self)` (account_move.py:6692).
    pub(crate) async fn open_reconcile_view(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let action = call_value(&recs.recs("line_ids").await?, "open_reconcile_view", &[], &Object::new()).await?;
        Ok(action.into())
    }
}

// ---------------------------------------------------------------------------
// action_open_exchange_items (account_move.py:6695-6699)
// ---------------------------------------------------------------------------

method! {
    /// `action_open_exchange_items(self, line_ids)` — `@api.model`
    /// (account_move.py:6695).
    pub(crate) async fn action_open_exchange_items(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let line_ids: Value = p.get("line_ids", Value::Bool(false))?;
        p.done()?;
        let mut action = ret_object(
            recs.model("ir.actions.act_window").call("_for_xml_id", &[v!("account.action_account_moves_all_grouped_matching")], &Object::new()).await?,
            "_for_xml_id",
        )?;
        action.insert("domain".to_string(), v!([v!(["id", "in", line_ids])]));
        Ok(Value::Object(action).into())
    }
}

// ---------------------------------------------------------------------------
// action_open_business_doc (account_move.py:6701-6724)
// ---------------------------------------------------------------------------

method! {
    /// `action_open_business_doc(self)`: open the business document (payment,
    /// bank transaction or the move itself) the entry belongs to.
    /// (account_move.py:6701)
    pub(crate) async fn action_open_business_doc(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let origin_payment_id = recs.recs("origin_payment_id").await?;
        let statement_line_id = recs.recs("statement_line_id").await?;
        let (name, res_model, res_id) = if !origin_payment_id.is_empty() {
            ("Payment".to_string(), "account.payment", id_value(&origin_payment_id)?)
        } else if !statement_line_id.is_empty() {
            ("Bank Transaction".to_string(), "account.bank.statement.line", id_value(&statement_line_id)?)
        } else {
            ("Journal Entry".to_string(), "account.move", id_value(recs)?)
        };
        Ok(v!({
            "name": name,
            "type": "ir.actions.act_window",
            "view_mode": "form",
            "views": v!([v!([false, "form"])]),
            "res_model": res_model,
            "res_id": res_id,
            "target": "current",
        })
        .into())
    }
}

// ---------------------------------------------------------------------------
// action_update_fpos_values (account_move.py:6726-6755)
// ---------------------------------------------------------------------------

method! {
    /// `action_update_fpos_values(self)`: update the account / taxes / prices
    /// of the invoice lines from the current fiscal position.
    /// (account_move.py:6726)
    pub(crate) async fn action_update_fpos_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let account_tax_model = recs.model("account.tax");
        let mut lines_to_recompute = recs.model("account.move.line").browse(());
        for line in recs.recs("invoice_line_ids").await?.iter() {
            if matches!(line.get("display_type").await?.as_str(), Some("line_section") | Some("line_note")) {
                continue;
            }
            let product = line.recs("product_id").await?;
            let account_id = line.recs("account_id").await?;
            if product.is_empty() && !account_id.is_empty() {
                // line.account_id = line.move_id.fiscal_position_id.map_account(line.account_id)
                let mapped = call_value(
                    &recs.recs("fiscal_position_id").await?,
                    "map_account",
                    &[id_value(&account_id)?],
                    &Object::new(),
                )
                .await?;
                line.set("account_id", mapped).await?;
            }
            if !line.get("price_unit").await?.is_truthy() {
                lines_to_recompute = lines_to_recompute.union_one(&line)?;
                continue;
            }
            let new_taxes = recs_of_value(
                call_value(&line, "_get_computed_taxes", &[], &Object::new()).await?,
                &account_tax_model,
            )?;

            // def filter_price_included(tax):
            //     return tax._is_price_included(line.document_tax_mode)
            let document_tax_mode = line.get("document_tax_mode").await?;
            let taxes_price_include_before = {
                let taxes = flatten_taxes(&line.recs("tax_ids").await?, &account_tax_model).await?;
                filter_price_included(&taxes, &document_tax_mode).await?
            };
            let taxes_price_include_after = {
                let taxes = flatten_taxes(&new_taxes, &account_tax_model).await?;
                filter_price_included(&taxes, &document_tax_mode).await?
            };
            if taxes_price_include_before != taxes_price_include_after {
                // line.price_unit = line.product_id._get_tax_included_unit_price_from_price(
                //     line.price_unit, line.tax_ids,
                //     fiscal_position=line.move_id.fiscal_position_id,
                //     product_taxes_after_fp=new_taxes,
                //     document_tax_mode=line.document_tax_mode,
                // )
                let price_unit = call_value(
                    &product,
                    "_get_tax_included_unit_price_from_price",
                    &[line.get("price_unit").await?, rec_ids_value(&line.recs("tax_ids").await?)?],
                    &vals! {
                        "fiscal_position": id_value(&recs.recs("fiscal_position_id").await?)?,
                        "product_taxes_after_fp": rec_ids_value(&new_taxes)?,
                        "document_tax_mode": document_tax_mode,
                    },
                )
                .await?;
                line.set("price_unit", price_unit).await?;
            }
        }
        // container = {'records': self}
        // with self._check_balanced(container), self._sync_dynamic_lines(container):
        //     self.env.add_to_compute(lines_to_recompute._fields['price_unit'], lines_to_recompute)
        //     self.env.add_to_compute(self.invoice_line_ids._fields['tax_ids'], self.invoice_line_ids)
        //     self.env.add_to_compute(self.line_ids._fields['account_id'], self.line_ids)
        //
        // The two context managers run through their in-crate closure-taking
        // forms (units account-mdl-account_move_3 / account-mdl-account_move_4).
        let container: crate::models::account_move_4::SyncContainer =
            Arc::new(std::sync::Mutex::new(recs.clone()));
        crate::models::account_move_3::checks::check_balanced_impl(
            recs,
            &container,
            crate::models::account_move_4::sync_stack::sync_dynamic_lines_impl(
                recs,
                &container,
                async {
                    let env = recs.env();
                    env.add_to_compute(
                        &odoo_orm::fields::field_key("account.move.line", "price_unit"),
                        &lines_to_recompute,
                    )?;
                    env.add_to_compute(
                        &odoo_orm::fields::field_key("account.move.line", "tax_ids"),
                        &recs.recs("invoice_line_ids").await?,
                    )?;
                    env.add_to_compute(
                        &odoo_orm::fields::field_key("account.move.line", "account_id"),
                        &recs.recs("line_ids").await?,
                    )?;
                    Ok(())
                },
            ),
        )
        .await?;
        Ok(Ret::None)
    }
}

/// `def filter_price_included(tax): return tax._is_price_included(mode)` — the
/// taxes of ``taxes`` kept when `_is_price_included` is true for ``mode``.
async fn filter_price_included(taxes: &Records, mode: &Value) -> OdooResult<Records> {
    taxes
        .filtered(|tax| {
            let mode = mode.clone();
            Box::pin(async move {
                Ok(call_bool(tax, "_is_price_included", &[mode], &Object::new()).await?)
            })
        })
        .await
}

/// `taxes.flatten_taxes_hierarchy()`: the flattened hierarchy, read back as a
/// recordset from the dynamic call.
async fn flatten_taxes(taxes: &Records, model: &Records) -> OdooResult<Records> {
    recs_of_value(
        call_value(taxes, "flatten_taxes_hierarchy", &[], &Object::new()).await?,
        model,
    )
}

// ---------------------------------------------------------------------------
// open_created_caba_entries / open_adjusting_* (account_move.py:6757-6786)
// ---------------------------------------------------------------------------

method! {
    /// `open_created_caba_entries(self)` (account_move.py:6757).
    pub(crate) async fn open_created_caba_entries(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let view = recs.env().ref_("account.view_move_tree", true).await?;
        let view_id = match view {
            Some(view) => id_value(&view)?,
            None => Value::Bool(false),
        };
        let caba_ids = rec_ids_value(&recs.recs("tax_cash_basis_created_move_ids").await?)?;
        Ok(v!({
            "type": "ir.actions.act_window",
            "name": "Cash Basis Entries",
            "res_model": "account.move",
            "view_mode": "form",
            "domain": v!([v!(["id", "in", caba_ids])]),
            "views": v!([v!([view_id, "list"]), v!([false, "form"])]),
        })
        .into())
    }
}

method! {
    /// `open_adjusting_entries(self)` (account_move.py:6768).
    pub(crate) async fn open_adjusting_entries(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let action = call_value(
            &recs.recs("adjusting_entries_move_ids").await?,
            "_get_records_action",
            &[],
            &vals! {"name": "Adjusting Entries"},
        )
        .await?;
        Ok(action.into())
    }
}

method! {
    /// `open_adjusting_entry_origin_moves(self)` (account_move.py:6772).
    pub(crate) async fn open_adjusting_entry_origin_moves(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let adjusting_entries_move_ids = recs.recs("adjusting_entries_move_ids").await?;
        let label = if adjusting_entries_move_ids.len() == 1 {
            recs.get("adjusting_entry_origin_label").await?.to_string()
        } else {
            "Invoices".to_string()
        };
        let action = call_value(
            &recs.recs("adjusting_entry_origin_move_ids").await?,
            "_get_records_action",
            &[],
            &vals! {"name": label},
        )
        .await?;
        Ok(action.into())
    }
}

method! {
    /// `open_journal_items(self)` (account_move.py:6777).
    pub(crate) async fn open_journal_items(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        Ok(v!({
            "name": "Journal Items",
            "type": "ir.actions.act_window",
            "res_model": "account.move.line",
            "target": "current",
            "views": v!([v!([false, "list"])]),
            "domain": v!([
                v!(["move_id", "=", id_value(recs)?]),
                v!(["display_type", "not in", v!(["line_section", "line_subsection", "line_note"])]),
            ]),
        })
        .into())
    }
}

// ---------------------------------------------------------------------------
// action_open_reversal_moves / action_open_reversed_entry
// (account_move.py:6788-6796)
// ---------------------------------------------------------------------------

method! {
    /// `action_open_reversal_moves(self)` (account_move.py:6788).
    pub(crate) async fn action_open_reversal_moves(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let name = if call_bool(recs, "is_sale_document", &[v!(true)], &Object::new()).await? {
            "Credit Notes"
        } else {
            "Refunds"
        };
        let action = call_value(&recs.recs("reversal_move_ids").await?, "_get_records_action", &[], &vals! {"name": name}).await?;
        Ok(action.into())
    }
}

method! {
    /// `action_open_reversed_entry(self)` (account_move.py:6793).
    pub(crate) async fn action_open_reversed_entry(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let name = if call_bool(recs, "is_purchase_document", &[v!(true)], &Object::new()).await? {
            "Invoices"
        } else {
            "Vendor Bills"
        };
        let action = call_value(&recs.recs("reversed_entry_id").await?, "_get_records_action", &[], &vals! {"name": name}).await?;
        Ok(action.into())
    }
}

// ---------------------------------------------------------------------------
// action_switch_move_type (account_move.py:6798-6822)
// ---------------------------------------------------------------------------

method! {
    /// `action_switch_move_type(self)`: switch between invoice and refund for
    /// every draft move. (account_move.py:6798)
    pub(crate) async fn action_switch_move_type(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for move_ in recs.iter() {
            if move_.get("move_type").await?.as_str() == Some("entry") {
                return Err(OdooError::validation("This action isn't available for this document."));
            }
        }
        for move_ in recs.iter() {
            if move_.get("state").await?.as_str() != Some("draft") {
                return Err(OdooError::validation("You can only switch the type of a draft document."));
            }
        }

        for move_ in recs.iter() {
            let move_type = move_.get("move_type").await?.to_string();
            // in_out, old_move_type = move.move_type.split('_')
            let (in_out, old_move_type) = match move_type.split_once('_') {
                Some(parts) => parts,
                None => {
                    return Err(OdooError::internal(format!(
                        "ValueError: not enough values to unpack (expected 2) for {move_type:?}"
                    )));
                }
            };
            let new_move_type =
                format!("{in_out}_{}", if old_move_type == "refund" { "invoice" } else { "refund" });
            move_.set("name", Value::Bool(false)).await?;
            move_
                .write(vals! {
                    "move_type": new_move_type,
                    "currency_id": id_value(&move_.recs("currency_id").await?)?,
                    "fiscal_position_id": id_value(&move_.recs("fiscal_position_id").await?)?,
                })
                .await?;
            if float_or_zero(&move_.get("amount_total").await?) < 0.0 {
                let mut line_ids_commands: Vec<Value> = Vec::new();
                for line in move_.recs("line_ids").await?.iter() {
                    if line.get("display_type").await?.as_str() != Some("product") {
                        continue;
                    }
                    // Command.update(line.id, {
                    //     'quantity': -line.quantity,
                    //     'extra_tax_data': self.env['account.tax']
                    //         ._reverse_quantity_base_line_extra_tax_data(line.extra_tax_data),
                    // })
                    let quantity = -float_or_zero(&line.get("quantity").await?);
                    let extra_tax_data = call_value(
                        &recs.model("account.tax"),
                        "_reverse_quantity_base_line_extra_tax_data",
                        &[line.get("extra_tax_data").await?],
                        &Object::new(),
                    )
                    .await?;
                    let mut vals = Object::new();
                    vals.insert("quantity".to_string(), Value::from(quantity));
                    vals.insert("extra_tax_data".to_string(), extra_tax_data);
                    line_ids_commands.push(Value::Tuple(vec![
                        Value::Int(Command::Update.code()),
                        id_value(&line)?,
                        Value::Object(vals),
                    ]));
                }
                move_.write(vals! {"line_ids": Value::from_vec(line_ids_commands)}).await?;
            }
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// get_currency_rate / refresh_invoice_currency_rate
// (account_move.py:6824-6840)
// ---------------------------------------------------------------------------

method! {
    /// `get_currency_rate(self, company_id, to_currency_id, requested_date)`
    /// (account_move.py:6824).
    pub(crate) async fn get_currency_rate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let company_id: i64 = p.get("company_id", 0)?;
        let to_currency_id: i64 = p.get("to_currency_id", 0)?;
        let requested_date: String = p.get("requested_date", String::new())?;
        p.done()?;
        let company = recs.model("res.company").browse(vec![Id::Db(company_id)]);
        let to_currency = recs.model("res.currency").browse(vec![Id::Db(to_currency_id)]);
        // _get_conversion_rate return the first rate before the given date,
        // usually the rate for the previous day. Therefore, we need to give
        // the next day.
        // next_day = (date.fromisoformat(requested_date) + timedelta(days=1)).isoformat()
        let requested = chrono::NaiveDate::parse_from_str(&requested_date, "%Y-%m-%d")
            .map_err(|err| OdooError::internal(format!("invalid date {requested_date:?}: {err}")))?;
        let next_day = (requested + chrono::Duration::days(1)).format("%Y-%m-%d").to_string();
        let rate = call_value(
            &recs.model("res.currency"),
            "_get_conversion_rate",
            &[],
            &vals! {
                "from_currency": id_value(&company.recs("currency_id").await?)?,
                "to_currency": id_value(&to_currency)?,
                "company": id_value(&company)?,
                "date": next_day,
            },
        )
        .await?;
        Ok(rate.into())
    }
}

method! {
    /// `refresh_invoice_currency_rate(self)` (account_move.py:6838).
    pub(crate) async fn refresh_invoice_currency_rate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for move_ in recs.iter() {
            let expected = move_.get("expected_currency_rate").await?;
            move_.set("invoice_currency_rate", expected).await?;
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// action_register_payment / action_force_register_payment
// (account_move.py:6842-6852)
// ---------------------------------------------------------------------------

method! {
    /// `action_register_payment(self)` (account_move.py:6842).
    pub(crate) async fn action_register_payment(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for m in recs.iter() {
            if m.get("state").await?.as_str() != Some("posted") {
                return Err(OdooError::user("You can only register payment for posted journal entries."));
            }
        }
        recs.call("action_force_register_payment", &[], &Object::new()).await
    }
}

method! {
    /// `action_force_register_payment(self)` (account_move.py:6847).
    pub(crate) async fn action_force_register_payment(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for m in recs.iter() {
            if m.get("move_type").await?.as_str() == Some("entry") {
                return Err(OdooError::user("You cannot register payments for miscellaneous entries."));
            }
        }
        for m in recs.iter() {
            if m.get("payment_state").await?.as_str() == Some("blocked") {
                return Err(OdooError::user("You cannot register payments for blocked invoices."));
            }
        }
        let action = call_value(&recs.recs("line_ids").await?, "action_register_payment", &[], &Object::new()).await?;
        Ok(action.into())
    }
}

// ---------------------------------------------------------------------------
// action_duplicate / action_send_and_print / action_invoice_sent
// (account_move.py:6854-6885)
// ---------------------------------------------------------------------------

method! {
    /// `action_duplicate(self)`: offer the possibility to duplicate thanks to
    /// a button instead of a hidden menu, which is more visible.
    /// (account_move.py:6854)
    pub(crate) async fn action_duplicate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let mut action = ret_object(
            recs.model("ir.actions.actions").call("_for_xml_id", &[v!("account.action_move_journal_line")], &Object::new()).await?,
            "_for_xml_id",
        )?;
        // action['context'] = dict(self.env.context)
        // action['context']['view_no_maturity'] = False
        let mut context = recs.env().context().clone();
        context.insert("view_no_maturity".to_string(), Value::Bool(false));
        action.insert("context".to_string(), Value::Object(context));
        let view = recs.env().ref_("account.view_move_form", true).await?;
        let view_id = match view {
            Some(view) => id_value(&view)?,
            None => Value::Bool(false),
        };
        action.insert("views".to_string(), v!([v!([view_id, "form"])]));
        let copy = recs.copy(None).await?;
        action.insert("res_id".to_string(), id_value(&copy)?);
        Ok(Value::Object(action).into())
    }
}

method! {
    /// `action_send_and_print(self)` (account_move.py:6864).
    pub(crate) async fn action_send_and_print(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        call_value(
            &recs.model("account.move.send"),
            "_check_move_constraints",
            &[rec_ids_value(recs)?],
            &Object::new(),
        )
        .await?;
        Ok(v!({
            "name": "Send",
            "type": "ir.actions.act_window",
            "view_mode": "form",
            "res_model": if recs.len() == 1 { "account.move.send.wizard" } else { "account.move.send.batch.wizard" },
            "target": "new",
            "context": v!({
                "active_model": "account.move",
                "active_ids": super::util::ids_param(recs)?,
            }),
        })
        .into())
    }
}

method! {
    /// `action_invoice_sent(self)`: open a window to compose an email, with
    /// the edi invoice template message loaded by default.
    /// (account_move.py:6878)
    pub(crate) async fn action_invoice_sent(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let mut report_action =
            ret_object(recs.call("action_send_and_print", &[], &Object::new()).await?, "action_send_and_print")?;
        // report_action['context'].update({'allow_partners_without_mail': True})
        let mut context = match report_action.get("context") {
            Some(Value::Object(context)) => context.clone(),
            Some(other) => {
                return Err(OdooError::internal(format!(
                    "action_send_and_print() context must be a dict, got {}",
                    other.py_repr()
                )));
            }
            None => {
                return Err(OdooError::internal(
                    "action_send_and_print() did not return a 'context' key",
                ));
            }
        };
        context.insert("allow_partners_without_mail".to_string(), Value::Bool(true));
        report_action.insert("context".to_string(), Value::Object(context));
        let action = call_value(
            recs,
            "_get_action_with_base_document_layout_configurator",
            &[Value::Object(report_action)],
            &Object::new(),
        )
        .await?;
        Ok(action.into())
    }
}

// ---------------------------------------------------------------------------
// action_invoice_download_pdf / action_move_download_all
// (account_move.py:6887-6917)
// ---------------------------------------------------------------------------

method! {
    /// `action_invoice_download_pdf(self, target="download")`
    /// (account_move.py:6887).
    pub(crate) async fn action_invoice_download_pdf(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let target: String = p.get("target", "download".to_string())?;
        p.done()?;
        // f'/account/download_invoice_documents/{",".join(map(str, self.ids))}/pdf'
        let ids = recs
            .ids()
            .iter()
            .map(|id| id.as_i64().map(|db| db.to_string()).unwrap_or_default())
            .collect::<Vec<_>>()
            .join(",");
        Ok(v!({
            "type": "ir.actions.act_url",
            "url": format!("/account/download_invoice_documents/{ids}/pdf"),
            "target": target,
        })
        .into())
    }
}

method! {
    /// `action_move_download_all(self)`: download the documents of every move
    /// that has one. (account_move.py:6894)
    pub(crate) async fn action_move_download_all(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // A posted move without any stored file gets a proforma, so it is
        // always exportable. Other moves are checked without generating
        // anything: the download route does it.
        let moves_to_export = recs
            .filtered(|m| {
                Box::pin(async move {
                    let posted_without_file = m.get("state").await?.as_str() == Some("posted")
                        && !(call_bool(m, "is_purchase_document", &[v!(true)], &Object::new()).await?
                            && !m.recs("attachment_ids").await?.is_empty());
                    if posted_without_file {
                        return Ok(true);
                    }
                    // m._get_move_zip_export_docs(allow_fallback=False)
                    let docs = call_value(m, "_get_move_zip_export_docs", &[], &vals! {"allow_fallback": false}).await?;
                    Ok(docs.is_truthy())
                })
            })
            .await?;

        if moves_to_export.is_empty() {
            return Ok(v!({
                "type": "ir.actions.client",
                "tag": "display_notification",
                "params": v!({
                    "message": "No files found to download",
                    "type": "warning",
                    "sticky": false,
                }),
            })
            .into());
        }
        // f'/account/download_move_attachments/{",".join(str(move_id) for move_id in moves_to_export.ids)}'
        let ids = moves_to_export
            .ids()
            .iter()
            .map(|id| id.as_i64().map(|db| db.to_string()).unwrap_or_default())
            .collect::<Vec<_>>()
            .join(",");
        Ok(v!({
            "type": "ir.actions.act_url",
            "url": format!("/account/download_move_attachments/{ids}"),
            "target": "download",
        })
        .into())
    }
}

// ---------------------------------------------------------------------------
// action_print_pdf / preview_invoice / action_reverse
// (account_move.py:6919-6939)
// ---------------------------------------------------------------------------

method! {
    /// `action_print_pdf(self)` (account_move.py:6919).
    pub(crate) async fn action_print_pdf(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        // invoice_template = self.env['account.move.send']._get_default_pdf_report_id(self)
        let template = recs_of_value(
            call_value(&recs.model("account.move.send"), "_get_default_pdf_report_id", &[rec_ids_value(recs)?], &Object::new()).await?,
            &recs.model("ir.actions.report"),
        )?;
        // report_action = invoice_template.report_action(self.id, config=False)
        let report_action = call_value(&template, "report_action", &[id_value(recs)?], &vals! {"config": false}).await?;
        let action =
            call_value(recs, "_get_action_with_base_document_layout_configurator", &[report_action], &Object::new()).await?;
        Ok(action.into())
    }
}

method! {
    /// `preview_invoice(self)` (account_move.py:6925).
    pub(crate) async fn preview_invoice(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let url = call_value(recs, "get_portal_url", &[], &Object::new()).await?;
        Ok(v!({
            "type": "ir.actions.act_url",
            "target": "new",
            "url": url,
        })
        .into())
    }
}

method! {
    /// `action_reverse(self)` (account_move.py:6933).
    pub(crate) async fn action_reverse(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut action = ret_object(
            recs.model("ir.actions.actions").call("_for_xml_id", &[v!("account.action_view_account_move_reversal")], &Object::new()).await?,
            "_for_xml_id",
        )?;
        if call_bool(recs, "is_invoice", &[], &Object::new()).await? {
            action.insert("name".to_string(), v!("Credit Note"));
        }
        Ok(Value::Object(action).into())
    }
}

// ---------------------------------------------------------------------------
// action_post / _get_moves_requiring_confirmation /
// action_validate_moves_with_confirmation (account_move.py:6941-7001)
// ---------------------------------------------------------------------------

method! {
    /// `action_post(self)`: validate the moves, with the abnormal-amount /
    /// abnormal-date confirmation wizard when the detection is enabled.
    /// (account_move.py:6941)
    pub(crate) async fn action_post(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Disabled by default to avoid breaking automated action flow
        let detection_enabled = recs
            .env()
            .context()
            .get("disable_abnormal_invoice_detection")
            .map(Value::is_truthy)
            .unwrap_or(true);
        let abnormal = recs
            .filtered(|m| {
                Box::pin(async move {
                    Ok(m.get("abnormal_amount_warning").await?.is_truthy()
                        || m.get("abnormal_date_warning").await?.is_truthy())
                })
            })
            .await?;
        if !detection_enabled && !abnormal.is_empty() {
            // wizard = self.env['validate.account.move'].create(
            //     {'move_ids': [Command.set(self.ids)]})
            let wizard = recs
                .model("validate.account.move")
                .create(vec![vals! {
                    "move_ids": Value::from_vec([Value::Tuple(vec![
                        Value::Int(Command::Set.code()),
                        Value::Int(0),
                        super::util::ids_param(recs)?,
                    ])]),
                }])
                .await?;
            return Ok(v!({
                "name": "Confirm Entries",
                "type": "ir.actions.act_window",
                "res_model": "validate.account.move",
                "res_id": id_value(&wizard)?,
                "view_mode": "form",
                "target": "new",
            })
            .into());
        }
        if !recs.is_empty() {
            call_value(recs, "_post", &[], &vals! {"soft": false}).await?;
        }
        // if autopost_bills_wizard := self._show_autopost_bills_wizard():
        let autopost_bills_wizard = call_value(recs, "_show_autopost_bills_wizard", &[], &Object::new()).await?;
        if autopost_bills_wizard.is_truthy() {
            return Ok(autopost_bills_wizard.into());
        }
        // Only the company's opening move should create opening balance statement lines
        let opening_move = recs.recs("company_id").await?.recs("account_opening_move_id").await?;
        if !recs.is_empty() && *recs == opening_move {
            call_value(recs, "_create_opening_balance_bank_statements", &[], &Object::new()).await?;
        }
        Ok(Value::Bool(false).into())
    }
}

method! {
    /// `_get_moves_requiring_confirmation(self)`: return the subset of moves
    /// that require confirmation before validation. (account_move.py:6967)
    pub(crate) async fn _get_moves_requiring_confirmation(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let today = date_context_today(recs, None).await?;
        let requiring = recs
            .filtered(|move_| {
                Box::pin(async move {
                    // (move.date or move.invoice_date) > fields.Date.context_today(self)
                    let date = match date_of_value(&move_.get("date").await?)? {
                        Some(date) => Some(date),
                        None => date_of_value(&move_.get("invoice_date").await?)?,
                    };
                    if date.map(|date| date > today).unwrap_or(false) {
                        return Ok(true);
                    }
                    Ok(move_.get("restrict_mode_hash_table").await?.is_truthy())
                })
            })
            .await?;
        Ok(requiring.into())
    }
}

method! {
    /// `action_validate_moves_with_confirmation(self)`: if
    /// 'restrict_mode_hash_table' is enabled or future-dated moves, open a
    /// confirmation wizard; otherwise, validate moves directly.
    /// (account_move.py:6974)
    pub(crate) async fn action_validate_moves_with_confirmation(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let draft_moves = recs
            .filtered(|m| {
                Box::pin(async move {
                    Ok(m.get("state").await?.as_str() == Some("draft")
                        && !m.recs("line_ids").await?.is_empty())
                })
            })
            .await?;
        if draft_moves.is_empty() {
            return Err(OdooError::user("There are no journal items in the draft state to post."));
        }

        let need_confirmation_moves = recs_of_value(
            call_value(&draft_moves, "_get_moves_requiring_confirmation", &[], &Object::new()).await?,
            recs,
        )?;

        let direct_validate_moves = draft_moves.difference(&need_confirmation_moves)?;
        if !direct_validate_moves.is_empty() {
            call_value(&direct_validate_moves, "_post", &[], &vals! {"soft": false}).await?;
        }
        if !need_confirmation_moves.is_empty() {
            let wizard = recs
                .model("validate.account.move")
                .create(vec![vals! {
                    "move_ids": Value::from_vec([Value::Tuple(vec![
                        Value::Int(Command::Set.code()),
                        Value::Int(0),
                        super::util::ids_param(&need_confirmation_moves)?,
                    ])]),
                }])
                .await?;
            let view = recs.env().ref_("account.validate_account_move_view", true).await?;
            let view_id = match view {
                Some(view) => id_value(&view)?,
                None => Value::Bool(false),
            };
            return Ok(v!({
                "name": "Confirm Entries",
                "type": "ir.actions.act_window",
                "res_model": "validate.account.move",
                "res_id": id_value(&wizard)?,
                "view_mode": "form",
                "view_id": view_id,
                "target": "new",
            })
            .into());
        }
        Ok(Value::Bool(false).into())
    }
}

