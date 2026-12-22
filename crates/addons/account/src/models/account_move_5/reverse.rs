//! The reversal and unlink machinery of `account.move`
//! (`odoo/addons/account/models/account_move.py` lines 5952-6054):
//! `_reverse_moves`, `_can_be_unlinked`, `_is_protected_by_audit_trail`,
//! `_get_active_accrual_domain`, `_unlink_or_reverse` and
//! `_get_lines_with_wrong_partner`.

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::{call_recs, call_value, rec_ids_value, type_reverse_map};

method! {
    /// `_reverse_moves(self, default_values_list=None, cancel=False)`
    /// (account_move.py:5952): reverse a recordset of account.move.
    /// If cancel parameter is true, the reconcilable or liquidity lines
    /// of each original move will be reconciled with its reverse's.
    /// :param default_values_list: A list of default values to consider per move.
    ///                             ('type' & 'reversed_entry_id' are computed in the method).
    /// :return:                    An account.move recordset, reverse of the current self.
    pub async fn _reverse_moves(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let default_values_list: Value = p.opt("default_values_list")?.unwrap_or(Value::Bool(false));
        let cancel: bool = p.get("cancel", false)?;
        p.done()?;
        let move_model = recs.model("account.move");
        let mut default_values_items: Vec<Object> = match &default_values_list {
            value if value.is_truthy() => {
                let items = value.as_slice().map(|items| items.to_vec()).unwrap_or_default();
                let mut items_out = Vec::with_capacity(items.len());
                for item in items {
                    items_out.push(
                        item.as_object()
                            .cloned()
                            .ok_or_else(|| OdooError::internal("default_values_list entries must be dicts"))?,
                    );
                }
                items_out
            }
            _ => {
                // default_values_list = [{} for move in self]
                (0..recs.len()).map(|_| Object::new()).collect()
            }
        };

        let mut reverse_moves = move_model.browse(());
        // Python `zip(self, default_values_list)` truncates to the shortest
        for (index, mv) in recs.iter().enumerate() {
            let default_values = match default_values_items.get_mut(index) {
                Some(default_values) => default_values,
                None => break,
            };
            let move_type = mv.get("move_type").await?.to_string();
            default_values.insert("move_type".to_string(), Value::from(type_reverse_map(&move_type)?));
            default_values.insert("reversed_entry_id".to_string(), mv.get("id").await?);
            default_values.insert(
                "partner_id".to_string(),
                mv.recs("partner_id").await?.get("id").await?,
            );
            default_values.insert("document_tax_mode".to_string(), mv.get("document_tax_mode").await?);
            let copied = mv
                .with_context(vals! {
                    "move_reverse_cancel": cancel,
                    "include_business_fields": true,
                    "skip_invoice_sync": move_type == "entry",
                })
                .copy(Some(default_values.clone()))
                .await?;
            reverse_moves = reverse_moves.concat_one(&copied)?;
        }

        // reversed_storno = {reverse_line: not line.is_storno for move, reverse_move in
        //                    zip(self, reverse_moves)
        //                    if move.move_type == 'entry' and move.company_id.account_storno
        //                    for line, reverse_line in zip(move.line_ids, reverse_move.line_ids, strict=True)}
        // The Python dict is keyed by the reverse lines; the port keeps the
        // (reverse line id, is_storno) pairs.
        let mut reversed_storno: Vec<(Value, bool)> = Vec::new();
        for (index, mv) in recs.iter().enumerate() {
            let move_type = mv.get("move_type").await?;
            let move_reverse = reverse_moves.ids().get(index).map(|id| move_model.browse(vec![id.clone()]));
            let Some(reverse_move) = move_reverse else { break };
            let account_storno = mv.recs("company_id").await?.get("account_storno").await?;
            if move_type == v!("entry") && account_storno.is_truthy() {
                let lines = mv.recs("line_ids").await?;
                let reverse_lines = reverse_move.recs("line_ids").await?;
                if lines.len() != reverse_lines.len() {
                    // Python zip(..., strict=True)
                    return Err(OdooError::internal(
                        "zip() argument 2 is shorter than argument 1 (strict=True)",
                    ));
                }
                for (line, reverse_line) in lines.iter().zip(reverse_lines.iter()) {
                    let is_storno = line.get("is_storno").await?.is_truthy();
                    reversed_storno.push((Value::from(reverse_line.get("id").await?), !is_storno));
                }
            }
        }

        // reverse_moves.with_context(skip_invoice_sync=cancel).write({'line_ids': [
        //     Command.update(line.id, {...}) for line in reverse_moves.line_ids
        //     if line.move_id.move_type == 'entry' or line.display_type == 'cogs']})
        let reverse_lines = reverse_moves.recs("line_ids").await?;
        let mut line_commands = Vec::new();
        for line in reverse_lines.iter() {
            let line_move_type = line.recs("move_id").await?.get("move_type").await?;
            let display_type = line.get("display_type").await?;
            if line_move_type == v!("entry") || display_type == v!("cogs") {
                let line_id = line.get("id").await?;
                let mut vals = vals! {
                    "balance": Value::from(-line.get("balance").await?.to_f64().unwrap_or(0.0)),
                    "amount_currency": Value::from(-line.get("amount_currency").await?.to_f64().unwrap_or(0.0)),
                };
                // **({'is_storno': reversed_storno[line]} if line in reversed_storno else {})
                if let Some((_, is_storno)) = reversed_storno.iter().find(|(reverse_line_id, _)| {
                    reverse_line_id.py_eq(&line_id)
                }) {
                    vals.insert("is_storno".to_string(), Value::from(*is_storno));
                }
                line_commands.push(Value::from_vec(vec![
                    Value::Int(Command::Update.code()),
                    line_id,
                    Value::Object(vals),
                ]));
            }
        }
        reverse_moves
            .with_context(vals! {"skip_invoice_sync": cancel})
            .write(vals! {"line_ids": Value::from_vec(line_commands)})
            .await?;

        // Reconcile moves together to cancel the previous one.
        if cancel {
            reverse_moves
                .with_context(vals! {"move_reverse_cancel": cancel})
                .call("_post", &[Value::Bool(false)], &Object::new())
                .await?;
        }

        Ok(Ret::Records(reverse_moves.with_env(recs.env().clone())))
    }
}

method! {
    /// `_can_be_unlinked(self)` (account_move.py:5999).
    pub async fn _can_be_unlinked(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let posted_before = recs.get("posted_before").await?;
        if !posted_before.is_truthy() {
            // an entry that was never posted is deleted, reversing it would
            // post amounts that never were posted
            return Ok(Ret::Value(Value::Bool(true)));
        }
        let company = recs.recs("company_id").await?;
        let tax_lock_date = call_value(
            company
                .call("_get_user_lock_date", &[v!("tax_lock_date")], &Object::new())
                .await?,
        );
        let fiscal_lock_date = call_value(
            company
                .call("_get_user_fiscal_lock_date", &[rec_ids_value(&recs.recs("journal_id").await?)?], &Object::new())
                .await?,
        );
        let state = recs.get("state").await?;
        let posted = state == v!("posted");
        // posted_caba_entry = self.state == 'posted' and
        //     (self.tax_cash_basis_rec_id or self.tax_cash_basis_origin_move_id)
        let caba_rec = recs.recs("tax_cash_basis_rec_id").await?;
        let caba_origin = recs.recs("tax_cash_basis_origin_move_id").await?;
        let posted_caba_entry = posted && (!caba_rec.is_empty() || !caba_origin.is_empty());
        // posted_exchange_diff_entry = self.state == 'posted' and self.exchange_diff_partial_ids
        let exchange_diff_partials = recs.recs("exchange_diff_partial_ids").await?;
        let posted_exchange_diff_entry = posted && !exchange_diff_partials.is_empty();
        // not self.inalterable_hash and self.date > fiscal_lock_date
        // and not (posted_caba_entry and self.date <= tax_lock_date)
        // and not posted_exchange_diff_entry
        let date = recs.get("date").await?;
        let inalterable_hash = recs.get("inalterable_hash").await?;
        let after_fiscal_lock = matches!(
            date.py_cmp(&fiscal_lock_date),
            Some(std::cmp::Ordering::Greater)
        );
        let not_after_tax_lock = !matches!(
            date.py_cmp(&tax_lock_date),
            Some(std::cmp::Ordering::Greater)
        );
        let result = !inalterable_hash.is_truthy()
            && after_fiscal_lock
            && !(posted_caba_entry && not_after_tax_lock)
            && !posted_exchange_diff_entry;
        Ok(Ret::Value(Value::Bool(result)))
    }
}

method! {
    /// `_is_protected_by_audit_trail(self)` (account_move.py:6015).
    pub async fn _is_protected_by_audit_trail(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for mv in recs.iter() {
            let posted_before = mv.get("posted_before").await?;
            let restrictive = mv.recs("company_id").await?.get("restrictive_audit_trail").await?;
            if posted_before.is_truthy() && restrictive.is_truthy() {
                return Ok(Ret::Value(Value::Bool(true)));
            }
        }
        Ok(Ret::Value(Value::Bool(false)))
    }
}

method! {
    /// `_get_active_accrual_domain(self, date)` — `@api.model`
    /// (account_move.py:6019): the domain of active accrual entries which is
    /// of state posted and as of `date` and its reversal is not yet posted or
    /// its planned posted date is not reached yet.
    ///
    /// Python returns a `Domain` object; the port returns its legacy list
    /// representation.
    pub async fn _get_active_accrual_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let date: Value = p.get("date", Value::Bool(false))?;
        p.done()?;
        // Domain([
        //     ('state', '=', 'posted'),
        //     ('date', '<=', date),
        //     ('reversal_move_ids', 'not any', [('state', '!=', 'cancel'), ('date', '<=', date)]),
        // ])
        let domain = Domain::new(&v!([
            v!(["state", "=", "posted"]),
            v!(["date", "<=", date.clone()]),
            v!(["reversal_move_ids", "not any", v!([
                v!(["state", "!=", "cancel"]),
                v!(["date", "<=", date]),
            ])]),
        ]))?;
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

method! {
    /// `_unlink_or_reverse(self, default_values_list=None)`
    /// (account_move.py:6029).
    pub async fn _unlink_or_reverse(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let default_values_list: Value = p.opt("default_values_list")?.unwrap_or(Value::Bool(false));
        p.done()?;
        if recs.is_empty() {
            return Ok(Ret::None);
        }
        let move_model = recs.model("account.move");
        let mut to_unlink = move_model.browse(());
        let mut to_cancel = move_model.browse(());
        let mut to_reverse = move_model.browse(());
        for mv in recs.iter() {
            let can_be_unlinked = call_value(mv.call("_can_be_unlinked", &[], &Object::new()).await?);
            if !can_be_unlinked.is_truthy() {
                to_reverse = to_reverse.concat_one(&mv)?;
            } else {
                let protected = call_value(mv.call("_is_protected_by_audit_trail", &[], &Object::new()).await?);
                if protected.is_truthy() {
                    to_cancel = to_cancel.concat_one(&mv)?;
                } else {
                    to_unlink = to_unlink.concat_one(&mv)?;
                }
            }
        }
        // to_unlink.filtered(lambda m: m.state in ('posted', 'cancel')).button_draft()
        let to_draft = to_unlink
            .filtered(|m| {
                Box::pin(async move {
                    let state = m.get("state").await?;
                    Ok(state == v!("posted") || state == v!("cancel"))
                })
            })
            .await?;
        to_draft.call("button_draft", &[], &Object::new()).await?;
        // to_unlink.filtered(lambda m: m.state == 'draft').unlink()
        let to_unlink_draft = to_unlink
            .filtered(|m| Box::pin(async move { Ok(m.get("state").await? == v!("draft")) }))
            .await?;
        to_unlink_draft.unlink().await?;
        // to_cancel.filtered(lambda m: m.state != 'cancel').button_cancel()
        let to_cancel_active = to_cancel
            .filtered(|m| Box::pin(async move { Ok(m.get("state").await? != v!("cancel")) }))
            .await?;
        to_cancel_active.call("button_cancel", &[], &Object::new()).await?;
        Ok(Ret::Records(
            call_recs(
                to_reverse
                    .call("_reverse_moves", &[], &vals! {
                        "default_values_list": default_values_list,
                        "cancel": true,
                    })
                    .await?,
                &move_model,
            ),
        ))
    }
}

method! {
    /// `_get_lines_with_wrong_partner(self)` (account_move.py:6047).
    pub async fn _get_lines_with_wrong_partner(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let is_invoice = call_value(recs.call("is_invoice", &[], &Object::new()).await?);
        if !is_invoice.is_truthy() {
            return Ok(Ret::Records(recs.model("account.move.line")));
        }
        let commercial_partner = recs.recs("commercial_partner_id").await?;
        let lines = recs
            .recs("line_ids")
            .await?
            .filtered(|aml| {
                let commercial_partner = commercial_partner.clone();
                Box::pin(async move {
                    let partner = aml.recs("partner_id").await?;
                    let display_type = aml.get("display_type").await?;
                    Ok(partner.ids() != commercial_partner.ids()
                        && display_type != v!("line_section")
                        && display_type != v!("line_subsection")
                        && display_type != v!("line_note"))
                })
            })
            .await?;
        Ok(Ret::Records(lines))
    }
}
