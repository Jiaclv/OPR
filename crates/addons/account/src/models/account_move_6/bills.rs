//! The purchase-order / autopost-bills hooks of
//! `odoo/addons/account/models/account_move.py` lines 6619-6682 (unit
//! account-mdl-account_move_6): `_find_and_set_purchase_orders`,
//! `_link_bill_origin_to_purchase_orders`, `_autopost_bill` and
//! `_show_autopost_bills_wizard`.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::util::{call_bool, call_value, id_value};

method! {
    /// `_find_and_set_purchase_orders(self, po_references, partner_id,
    /// amount_total, from_ocr=False, timeout=10)`: hook to be used with
    /// purchase, so that vendor bills are sync/autocompleted with purchase
    /// orders. (account_move.py:6619)
    pub(crate) async fn _find_and_set_purchase_orders(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let po_references: Value = p.get("po_references", Value::Bool(false))?;
        let partner_id: Value = p.get("partner_id", Value::Bool(false))?;
        let amount_total: Value = p.get("amount_total", Value::Bool(false))?;
        let from_ocr: bool = p.get("from_ocr", false)?;
        let timeout: Value = p.get("timeout", Value::from(10))?;
        p.done()?;
        let _ = (po_references, partner_id, amount_total, from_ocr, timeout);
        recs.ensure_one()?;
        // hook to be used with purchase, so that vendor bills are
        // sync/autocompleted with purchase orders
        Ok(Ret::None)
    }
}

method! {
    /// `_link_bill_origin_to_purchase_orders(self, timeout=10)`
    /// (account_move.py:6623).
    pub(crate) async fn _link_bill_origin_to_purchase_orders(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let timeout: Value = p.get("timeout", Value::from(10))?;
        p.done()?;
        // self.get_purchase_types(): ['in_invoice', 'in_refund']
        let purchase_types = call_value(recs, "get_purchase_types", &[], &Object::new()).await?;
        let moves = recs
            .filtered(|m| {
                let purchase_types = purchase_types.clone();
                Box::pin(async move {
                    // m.move_type in self.get_purchase_types()
                    let move_type = m.get("move_type").await?;
                    Ok(purchase_types
                        .as_slice()
                        .map(|types| types.iter().any(|t| t.py_eq(&move_type)))
                        .unwrap_or(false))
                })
            })
            .await?;
        for move_ in moves.iter() {
            // references = re.findall(r"[^,\s]+", move.invoice_origin or "")
            let origin = move_.get("invoice_origin").await?;
            let origin = origin.as_str().unwrap_or("");
            static REFERENCE_RE: std::sync::LazyLock<regex::Regex> =
                std::sync::LazyLock::new(|| regex::Regex::new(r"[^,\s]+").unwrap());
            let references = Value::from_vec(
                REFERENCE_RE
                    .find_iter(origin)
                    .map(|m| Value::from(m.as_str()))
                    .collect::<Vec<_>>(),
            );
            // move._find_and_set_purchase_orders(
            //     references, move.partner_id.id, move.amount_total, timeout=timeout)
            move_
                .call(
                    "_find_and_set_purchase_orders",
                    &[
                        references,
                        id_value(&move_.recs("partner_id").await?)?,
                        move_.get("amount_total").await?,
                    ],
                    &vals! {"timeout": timeout.clone()},
                )
                .await?;
        }
        Ok(recs.clone().into())
    }
}

method! {
    /// `_autopost_bill(self)`: verify if the bill should be autoposted, if so,
    /// post it. (account_move.py:6629)
    pub(crate) async fn _autopost_bill(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let partner = recs.recs("partner_id").await?;
        if recs.recs("company_id").await?.get("autopost_bills").await?.is_truthy()
            && !partner.is_empty()
            && call_bool(recs, "is_purchase_document", &[v!(true)], &Object::new()).await?
            && partner.get("autopost_bills").await?.as_str() == Some("always")
            && !recs.get("abnormal_amount_warning").await?.is_truthy()
            && !recs.get("restrict_mode_hash_table").await?.is_truthy()
        {
            if !recs.recs("duplicated_ref_ids").await?.is_empty() {
                call_value(
                    recs,
                    "message_post",
                    &[],
                    &vals! {"body": "Auto-post was disabled on this invoice because a potential duplicate was detected."},
                )
                .await?;
            } else {
                recs.call("action_post", &[], &Object::new()).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_show_autopost_bills_wizard(self)` (account_move.py:6645).
    pub(crate) async fn _show_autopost_bills_wizard(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let partner = recs.recs("partner_id").await?;
        // all(not l.is_imported for l in self.line_ids)
        let mut all_not_imported = true;
        for line in recs.recs("line_ids").await?.iter() {
            if line.get("is_imported").await?.is_truthy() {
                all_not_imported = false;
                break;
            }
        }
        if recs.len() != 1
            || recs.get("state").await?.as_str() != Some("posted")
            || !call_bool(recs, "is_purchase_document", &[v!(true)], &Object::new()).await?
            || recs.get("restrict_mode_hash_table").await?.is_truthy()
            || all_not_imported
            || partner.is_empty()
            || partner.get("autopost_bills").await?.as_str() != Some("ask")
            || !recs.recs("company_id").await?.get("autopost_bills").await?.is_truthy()
            || recs.get("is_manually_modified").await?.is_truthy()
        {
            return Ok(Value::Bool(false).into());
        }
        // prev_bills_same_partner = self.search([...], order="create_date DESC", limit=10)
        let purchase_types = call_value(recs, "get_purchase_types", &[v!(true)], &Object::new()).await?;
        let domain = v!([
            v!(["id", "!=", id_value(recs)?]),
            v!(["partner_id", "=", id_value(&partner)?]),
            v!(["state", "=", "posted"]),
            v!(["move_type", "in", purchase_types]),
        ]);
        let prev_bills_same_partner = recs.search(&domain, 0, Some(10), Some("create_date DESC")).await?;
        let mut nb_unmodified_bills = 1; // +1 for current bill that hasn't been modified either
        for move_ in prev_bills_same_partner.iter() {
            if move_.get("is_manually_modified").await?.is_truthy() {
                break;
            }
            nb_unmodified_bills += 1;
        }
        if nb_unmodified_bills < 3 {
            return Ok(Value::Bool(false).into());
        }
        let wizard = recs
            .model("account.autopost.bills.wizard")
            .create(vec![vals! {
                "partner_id": id_value(&partner)?,
                "nb_unmodified_bills": Value::Int(nb_unmodified_bills),
            }])
            .await?;
        Ok(v!({
            "name": "Autopost Bills",
            "type": "ir.actions.act_window",
            "res_model": "account.autopost.bills.wizard",
            "res_id": id_value(&wizard)?,
            "views": v!([v!([false, "form"])]),
            "target": "new",
        })
        .into())
    }
}
