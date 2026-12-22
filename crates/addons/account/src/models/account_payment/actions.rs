//! Port of `odoo/addons/account/models/account_payment.py` lines 929-958,
//! 1042-1045 and 1192-1320: the ONCHANGE METHODS (`_inverse_memo`), the
//! CONSTRAINT METHODS (`_check_payment_method_line_id`, `_check_move_id`),
//! the display-name compute and the BUSINESS METHODS of `AccountPayment`
//! (unit account-mdl-account_payment).

use odoo::prelude::*;

use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;

use super::{ids_list_value_of, into_value, rec_ids_value_of, ret_value};

/// `self.env.ref(xml_id)` (raising when the external id does not exist).
async fn env_ref(recs: &Records, xml_id: &str) -> OdooResult<Records> {
    recs.env()
        .ref_(xml_id, true)
        .await?
        .ok_or_else(|| OdooError::missing(format!("No matching record found for external id '{xml_id}'")))
}

/// Python `recordset.id`: the id of a one-record recordset, `None` when empty.
fn single_id_value(recs: &Records) -> Value {
    match recs.ids().first() {
        Some(id) => id.to_value(),
        None => Value::Null,
    }
}

// ---------------------------------------------------------------------------
// ONCHANGE METHODS (account_payment.py:929-933).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_inverse_memo(self)` (account_payment.py:929).
    pub async fn _inverse_memo(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for payment in recs.iter() {
            let move_rec = payment.recs("move_id").await?;
            if !move_rec.is_empty() {
                move_rec.set("ref", payment.get("memo").await?).await?;
            }
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// CONSTRAINT METHODS (account_payment.py:939-958).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_check_payment_method_line_id(self)` (account_payment.py:940): ensure
    /// the 'payment_method_line_id' field is not null.
    /// Can't be done using the regular 'required=True' because the field is a
    /// computed editable stored one.
    pub async fn _check_payment_method_line_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for pay in recs.iter() {
            let method_line = pay.recs("payment_method_line_id").await?;
            if method_line.is_empty() {
                return Err(OdooError::validation("Please define a payment method line on your payment."));
            }
            let line_journal = method_line.recs("journal_id").await?;
            if !line_journal.is_empty() && line_journal != pay.recs("journal_id").await? {
                return Err(OdooError::validation(
                    "The selected payment method is not available for this payment, please select the payment method again.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_check_move_id(self)` (account_payment.py:951).
    pub async fn _check_move_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for payment in recs.iter() {
            let state = payment.get("state").await?;
            let in_draft_states = state == v!("draft") || state == v!("canceled");
            if !in_draft_states
                && payment.recs("move_id").await?.is_empty()
                && !payment.recs("outstanding_account_id").await?.is_empty()
            {
                return Err(OdooError::validation(
                    "A payment with an outstanding account cannot be confirmed without having a journal entry.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `_compute_display_name` (account_payment.py:1043).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_compute_display_name(self)` (account_payment.py:1043).
    pub async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for payment in recs.iter() {
            let name = payment.get("name").await?;
            let display_name = if name.is_truthy() { name } else { v!("Draft Payment") };
            payment.set("display_name", display_name).await?;
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// BUSINESS METHODS (account_payment.py:1192-1320).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `mark_as_sent(self)` (account_payment.py:1196).
    pub async fn mark_as_sent(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.write(vals! {"is_sent": true}).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `unmark_as_sent(self)` (account_payment.py:1199).
    pub async fn unmark_as_sent(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.write(vals! {"is_sent": false}).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `action_post(self)` (account_payment.py:1202): draft -> posted.
    pub async fn action_post(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Do not allow posting if the account is required but not trusted
        for payment in recs.iter() {
            let partner_bank = payment.recs("partner_bank_id").await?;
            let allow_out_payment = !partner_bank.is_empty() && partner_bank.get("allow_out_payment").await?.is_truthy();
            if payment.get("require_partner_bank_account").await?.is_truthy()
                && !allow_out_payment
                && payment.get("payment_type").await? == v!("outbound")
            {
                let method_name = payment.recs("payment_method_line_id").await?.get("name").await?.to_string();
                let partner = payment.recs("partner_id").await?.get("display_name").await?.to_string();
                return Err(OdooError::user(format!(
                    "To record payments with {method_name}, the recipient bank account must be manually \
                     validated. You should go on the partner bank account of {partner} in order to validate it."
                )));
            }
        }
        // Avoid going back one state when clicking on the confirm action in the payment list view and having paid expenses selected
        // We need to set values to each payment to avoid recomputation later
        let to_mark = recs
            .filtered(|pay| {
                Box::pin(async move {
                    let state = pay.get("state").await?;
                    Ok(!state.is_truthy() || state == v!("draft") || state == v!("paid"))
                })
            })
            .await?;
        to_mark.set("state", v!("paid")).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `action_validate(self)` (account_payment.py:1221).
    pub async fn action_validate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for payment in recs.iter() {
            if payment.get("outstanding_account_type").await? == v!("asset_cash") {
                return Err(OdooError::user("Payments linked to an Asset Cash account cannot be reconciled."));
            }
            if payment.get("state").await? != v!("paid") {
                return Err(OdooError::user("Payment must be in paid state to be reconciled."));
            }
            payment.set("state", v!("reconciled")).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `action_reject(self)` (account_payment.py:1229).
    pub async fn action_reject(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.set("state", v!("rejected")).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `action_cancel(self)` (account_payment.py:1232).
    pub async fn action_cancel(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.set("state", v!("canceled")).await?;
        let moves = recs.recs("move_id").await?;
        let draft_moves = moves
            .filtered(|m| Box::pin(async move { Ok(m.get("state").await? == v!("draft")) }))
            .await?;
        draft_moves.unlink().await?;
        moves.difference(&draft_moves)?.call("button_cancel", &[], &Object::new()).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `action_print_receipt(self)` (account_payment.py:1238).
    pub async fn action_print_receipt(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let report_action = env_ref(recs, "account.action_report_payment_receipt").await?;
        let action = report_action.call("report_action", &[rec_ids_value_of(recs)?], &Object::new()).await?;
        Ok(Ret::Value(into_value(action)))
    }
}

odoo_orm::method! {
    /// `button_request_cancel(self)` (account_payment.py:1242).
    pub async fn button_request_cancel(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let ret = recs.recs("move_id").await?.call("button_request_cancel", &[], &Object::new()).await?;
        Ok(Ret::Value(ret_value(ret, "account.move.button_request_cancel")?))
    }
}

odoo_orm::method! {
    /// `action_draft(self)` (account_payment.py:1245).
    pub async fn action_draft(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.set("state", v!("draft")).await?;
        recs.recs("move_id").await?.call("button_draft", &[], &Object::new()).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `button_open_invoices(self)` (account_payment.py:1249): redirect the
    /// user to the invoice(s) paid by this payment.
    /// :return:    An action on account.move.
    pub async fn button_open_invoices(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let invoices = recs.recs("reconciled_invoice_ids").await?.with_context(vals! {"create": false});
        let action = invoices
            .call("_get_records_action", &[], &vals! {"name": "Paid Invoices"})
            .await?;
        Ok(Ret::Value(into_value(action)))
    }
}

odoo_orm::method! {
    /// `button_open_bills(self)` (account_payment.py:1260): redirect the user
    /// to the bill(s) paid by this payment.
    /// :return:    An action on account.move.
    pub async fn button_open_bills(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;

        let mut action = v!({
            "name": "Paid Bills",
            "type": "ir.actions.act_window",
            "res_model": "account.move",
            "context": v!({"create": false}),
        });
        let bills = recs.recs("reconciled_bill_ids").await?;
        if bills.len() == 1 {
            action.insert("view_mode", v!("form"));
            action.insert("res_id", single_id_value(&bills));
        } else {
            action.insert("view_mode", v!("list,form"));
            action.insert(
                "domain",
                v!([v!(["id", "in", Value::from_vec(ids_list_value_of(&bills))])]),
            );
        }
        Ok(Ret::Value(action))
    }
}

odoo_orm::method! {
    /// `button_open_statement_lines(self)` (account_payment.py:1284):
    /// redirect the user to the statement line(s) reconciled to this payment.
    /// :return:    An action on account.move.
    pub async fn button_open_statement_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;

        let mut action = v!({
            "name": "Matched Transactions",
            "type": "ir.actions.act_window",
            "res_model": "account.bank.statement.line",
            "context": v!({"create": false}),
        });
        let statement_lines = recs.recs("reconciled_statement_line_ids").await?;
        if statement_lines.len() == 1 {
            action.insert("view_mode", v!("form"));
            action.insert("res_id", single_id_value(&statement_lines));
        } else {
            action.insert("view_mode", v!("list,form"));
            action.insert(
                "domain",
                v!([v!(["id", "in", Value::from_vec(ids_list_value_of(&statement_lines))])]),
            );
        }
        Ok(Ret::Value(action))
    }
}

odoo_orm::method! {
    /// `button_open_journal_entry(self)` (account_payment.py:1308): redirect
    /// the user to this payment journal.
    /// :return:    An action on account.move.
    pub async fn button_open_journal_entry(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        Ok(Ret::Value(v!({
            "name": "Journal Entry",
            "type": "ir.actions.act_window",
            "res_model": "account.move",
            "context": v!({"create": false}),
            "view_mode": "form",
            "res_id": single_id_value(&recs.recs("move_id").await?),
        })))
    }
}
