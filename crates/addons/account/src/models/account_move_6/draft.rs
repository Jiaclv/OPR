//! The reset-to-draft / cancel / block-payment buttons of
//! `odoo/addons/account/models/account_move.py` lines 7036-7223 (unit
//! account-mdl-account_move_6): `_is_draft_disabled`, `button_draft`,
//! `action_reset_selected_to_draft`, `_get_fields_to_detach`,
//! `_should_detach_attachments`, `_detach_attachments`,
//! `_unlink_next_draft_auto_post_moves`, `_check_draftable`, `button_hash`,
//! `button_request_cancel`, `button_cancel`, `action_toggle_block_payment`,
//! `action_activate_currency` and `action_delete_duplicates`.

use std::collections::HashSet;

use odoo::prelude::*;
use odoo_orm::fields_temporal::date_context_today;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_tools::sql::{SQL, SqlArg};

use super::util::{call_bool, call_value, db_id, format_date_naive, ids_param, ids_tuple_param};

method! {
    /// `_is_draft_disabled(self)` (account_move.py:7036).
    pub(crate) async fn _is_draft_disabled(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        Ok(Value::Bool(recs.get("need_cancel_request").await?.is_truthy()).into())
    }
}

// ---------------------------------------------------------------------------
// button_draft (account_move.py:7040-7060)
// ---------------------------------------------------------------------------

method! {
    /// `button_draft(self)`: reset the posted/cancelled entries to draft.
    /// (account_move.py:7040)
    pub(crate) async fn button_draft(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for move_ in recs.iter() {
            let state = move_.get("state").await?.to_string();
            if state != "cancel" && state != "posted" {
                return Err(OdooError::user("Only posted/cancelled journal entries can be reset to draft."));
            }
        }
        for move_ in recs.iter() {
            if call_bool(&move_, "_is_draft_disabled", &[], &Object::new()).await? {
                return Err(OdooError::user(
                    "You can't reset to draft those journal entries. You need to request a cancellation instead.",
                ));
            }
        }

        call_value(recs, "_check_draftable", &[], &Object::new()).await?;
        // We delete next auto_post move if draft
        call_value(recs, "_unlink_next_draft_auto_post_moves", &[], &Object::new()).await?;
        // We remove all the analytics entries for this journal
        let analytic_line_ids = recs
            .recs("line_ids")
            .await?
            .recs("analytic_line_ids")
            .await?
            .with_context(vals! {"skip_analytic_sync": true});
        analytic_line_ids.unlink().await?;
        let posted_moves = recs
            .filtered(|move_| Box::pin(async move { Ok(move_.get("state").await?.as_str() == Some("posted")) }))
            .await?;
        call_value(&posted_moves, "_update_standard_price", &[], &vals! {"reverse": true}).await?;
        call_value(&posted_moves, "_update_qty_available", &[], &vals! {"reverse": true}).await?;
        recs.set("state", "draft").await?;
        // with self.env.protecting(self.env['account.move']._get_protected_vals({}, self)):
        // `_get_protected_vals({}, moves)` protects nothing: the Python helper
        // (account_move.py:4008) skips every entry of the empty `vals` dict and
        // returns `[]`, so the block runs without protected fields. The port
        // cannot carry (field objects, records) pairs through a dynamic call
        // anyway (contract §13).
        recs.env()
            .protecting(Vec::new(), || async {
                let cogs_lines = recs
                    .recs("line_ids")
                    .await?
                    .filtered(|line| {
                        Box::pin(async move { Ok(line.get("display_type").await?.as_str() == Some("cogs")) })
                    })
                    .await?;
                cogs_lines.unlink().await?;
                Ok(())
            })
            .await?;
        recs.set("sending_data", Value::Bool(false)).await?;

        call_value(recs, "_detach_attachments", &[], &Object::new()).await?;
        Ok(Value::Bool(true).into())
    }
}

method! {
    /// `action_reset_selected_to_draft(self)`: reset every move to draft,
    /// keeping the entries in error and notifying the user about them.
    /// (account_move.py:7062)
    pub(crate) async fn action_reset_selected_to_draft(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if recs.is_empty() {
            return Ok(Value::Bool(false).into());
        }

        let mut failed_moves = recs.model("account.move").browse(());
        let mut has_reset = false;
        let mut last_error: Option<OdooError> = None;
        for move_ in recs.iter() {
            match move_.call("button_draft", &[], &Object::new()).await {
                Ok(_) => has_reset = true,
                // except UserError as error:
                Err(error) if error.is_user_error() => {
                    failed_moves = failed_moves.union_one(&move_)?;
                    last_error = Some(error);
                }
                Err(error) => return Err(error),
            }
        }

        if let Some(error) = last_error {
            if !has_reset {
                return Err(error);
            }
        }

        if !failed_moves.is_empty() {
            // self.env.user.partner_id._bus_send('account_notification', {...})
            let notification = v!({
                "type": "warning",
                "title": "Some entries could not be reset to draft",
                "message": format!(
                    "{} out of {} entries could not be reset to draft.",
                    failed_moves.len(),
                    recs.len(),
                ),
                "action_button": v!({
                    "name": "Open",
                    "action_name": "Entries in error",
                    "model": "account.move",
                    "res_ids": ids_param(&failed_moves)?,
                }),
            });
            call_value(
                &recs.env().user().recs("partner_id").await?,
                "_bus_send",
                &[v!("account_notification"), notification],
                &Object::new(),
            )
            .await?;
        }

        return Ok(v!({"type": "ir.actions.client", "tag": "soft_reload"}).into());
    }
}

// ---------------------------------------------------------------------------
// _get_fields_to_detach / _should_detach_attachments / _detach_attachments
// (account_move.py:7099-7130)
// ---------------------------------------------------------------------------

method! {
    /// `_get_fields_to_detach(self)`: returns a list of field names to detach
    /// on resetting an invoice to draft. Can be overridden by other modules to
    /// add more fields. (account_move.py:7099)
    pub(crate) async fn _get_fields_to_detach(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(v!(["invoice_pdf_report_file"]).into())
    }
}

method! {
    /// `_should_detach_attachments(self)` (account_move.py:7106).
    pub(crate) async fn _should_detach_attachments(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Value::Bool(call_bool(recs, "is_sale_document", &[], &Object::new()).await?).into())
    }
}

method! {
    /// `_detach_attachments(self)`: called by button_draft to detach specific
    /// attachments for the current journal entries to allow regeneration.
    /// (account_move.py:7109)
    pub(crate) async fn _detach_attachments(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let moves = recs
            .filtered(|move_| {
                Box::pin(async move {
                    Ok(call_bool(move_, "_should_detach_attachments", &[], &Object::new()).await?)
                })
            })
            .await?;
        // files_to_detach = self.env['ir.attachment'].sudo().search([
        //     ('res_model', '=', 'account.move'),
        //     ('res_id', 'in', moves.ids),
        //     ('res_field', 'in', self._get_fields_to_detach()),
        // ])
        let fields_to_detach = call_value(recs, "_get_fields_to_detach", &[], &Object::new()).await?;
        let files_to_detach = recs
            .model("ir.attachment")
            .sudo(true)
            .search(
                &v!([
                    v!(["res_model", "=", "account.move"]),
                    v!(["res_id", "in", ids_param(&moves)?]),
                    v!(["res_field", "in", fields_to_detach]),
                ]),
                0,
                None,
                None,
            )
            .await?;
        if !files_to_detach.is_empty() {
            files_to_detach.set("res_field", Value::Bool(false)).await?;
            let today = format_date_naive(recs, date_context_today(recs, None).await?).await?;
            let user_name = recs.env().user().get("name").await?.to_string();
            for attachment in files_to_detach.iter() {
                // attachment_name, attachment_extension = os.path.splitext(attachment.name)
                let name = attachment.get("name").await?.to_string();
                let path = std::path::Path::new(&name);
                let attachment_name = path
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().to_string())
                    .unwrap_or_else(|| name.clone());
                let attachment_extension = path
                    .extension()
                    .map(|ext| format!(".{}", ext.to_string_lossy()))
                    .unwrap_or_default();
                // attachment.name = _(
                //     '%(attachment_name)s (detached by %(user)s on %(date)s)%(attachment_extension)s', ...)
                attachment
                    .set(
                        "name",
                        format!("{attachment_name} (detached by {user_name} on {today}){attachment_extension}"),
                    )
                    .await?;
            }
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// _unlink_next_draft_auto_post_moves (account_move.py:7132-7159)
// ---------------------------------------------------------------------------

method! {
    /// `_unlink_next_draft_auto_post_moves(self)`: deletes auto_post
    /// recurrence following each move in self only if that next recurrence is
    /// in draft. (account_move.py:7132)
    pub(crate) async fn _unlink_next_draft_auto_post_moves(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // recurring_moves = self.filtered(lambda move: move.id and move.auto_post_origin_id.id)
        let recurring_moves = recs
            .filtered(|move_| {
                Box::pin(async move {
                    Ok(move_.id()?.is_truthy()
                        && move_.recs("auto_post_origin_id").await?.id()?.is_truthy())
                })
            })
            .await?;
        if recurring_moves.is_empty() {
            return Ok(Ret::None);
        }

        recs.flush_model(Some(&["date", "auto_post_origin_id"])).await?;
        // next_draft_moves_ids = [move_id for [move_id] in self.env.execute_query(SQL(
        //     """SELECT next_move.id
        //          FROM account_move AS current_move
        //          JOIN LATERAL (...) AS next_move ON TRUE
        //         WHERE current_move.id in %(ids)s
        //           AND next_move.state = 'draft'""",
        //     ids=recurring_moves._ids))]
        let sql = SQL::format(
            r#"
               SELECT next_move.id
                 FROM account_move AS current_move
                 JOIN LATERAL (
                          SELECT move.id, move.state
                            FROM account_move move
                           WHERE move.auto_post_origin_id = current_move.auto_post_origin_id
                             AND move.date > current_move.date
                        ORDER BY move.date, move.id
                           LIMIT 1
                      ) AS next_move ON TRUE
                WHERE current_move.id in %s
                  AND next_move.state = 'draft'
            "#,
            [SqlArg::Value(ids_tuple_param(&recurring_moves)?)],
        )?;
        let rows = recs.env().execute_query(&sql).await?;
        let next_draft_moves_ids: Vec<Id> = rows
            .iter()
            .filter_map(|row| row.first().and_then(Value::as_i64).map(Id::Db))
            .collect();
        recs.browse(next_draft_moves_ids).unlink().await?;
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// _check_draftable (account_move.py:7161-7179)
// ---------------------------------------------------------------------------

method! {
    /// `_check_draftable(self)`: refuse to reset to draft an exchange
    /// difference entry or a locked (hashed) entry. (account_move.py:7161)
    pub(crate) async fn _check_draftable(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut exchange_move_ids: HashSet<i64> = HashSet::new();
        if !recs.is_empty() {
            recs.model("account.partial.reconcile").flush_model(Some(&["exchange_move_id"])).await?;
            // sql = SQL("""SELECT DISTINCT exchange_move_id
            //              FROM account_partial_reconcile
            //              WHERE exchange_move_id IN %s""", tuple(self.ids))
            let sql = SQL::format(
                r#"
                    SELECT DISTINCT exchange_move_id
                    FROM account_partial_reconcile
                    WHERE exchange_move_id IN %s
                "#,
                [SqlArg::Value(ids_tuple_param(recs)?)],
            )?;
            let rows = recs.env().execute_query(&sql).await?;
            exchange_move_ids = rows
                .iter()
                .filter_map(|row| row.first().and_then(Value::as_i64))
                .collect();
        }

        for move_ in recs.iter() {
            let move_id = db_id(&move_.id()?)?;
            if exchange_move_ids.contains(&move_id) {
                return Err(OdooError::user("You cannot reset to draft an exchange difference journal entry."));
            }
            if move_.get("inalterable_hash").await?.is_truthy() {
                return Err(OdooError::user("You cannot reset to draft a locked journal entry."));
            }
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// button_hash / button_request_cancel / button_cancel
// (account_move.py:7181-7202)
// ---------------------------------------------------------------------------

method! {
    /// `button_hash(self)` (account_move.py:7181).
    pub(crate) async fn button_hash(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        call_value(recs, "_hash_moves", &[], &vals! {"force_hash": true}).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `button_request_cancel(self)`: hook allowing the localizations to
    /// request a cancellation from the government before cancelling the
    /// invoice. (account_move.py:7184)
    pub(crate) async fn button_request_cancel(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        if !recs.get("need_cancel_request").await?.is_truthy() {
            return Err(OdooError::user(
                "You can only request a cancellation for invoice sent to the government.",
            ));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `button_cancel(self)`: shortcut to move from posted to cancelled
    /// directly. This is useful for E-invoices that must not be changed when
    /// sent to the government. (account_move.py:7190)
    pub(crate) async fn button_cancel(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let moves_to_reset_draft = recs
            .filtered(|x| Box::pin(async move { Ok(x.get("state").await?.as_str() == Some("posted")) }))
            .await?;
        if !moves_to_reset_draft.is_empty() {
            call_value(&moves_to_reset_draft, "button_draft", &[], &Object::new()).await?;
        }

        for move_ in recs.iter() {
            if move_.get("state").await?.as_str() != Some("draft") {
                return Err(OdooError::user("Only draft journal entries can be cancelled."));
            }
        }

        call_value(&recs.recs("line_ids").await?, "remove_move_reconcile", &[], &Object::new()).await?;
        recs.recs("payment_ids").await?.set("state", "canceled").await?;
        recs.write(vals! {"auto_post": "no", "state": "cancel"}).await?;
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// action_toggle_block_payment / action_activate_currency
// (account_move.py:7204-7219)
// ---------------------------------------------------------------------------

method! {
    /// `action_toggle_block_payment(self)` (account_move.py:7204).
    pub(crate) async fn action_toggle_block_payment(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let payment_state = recs.get("payment_state").await?.to_string();
        if payment_state == "blocked" {
            recs.set("payment_state", "not_paid").await?;
            // self.env.add_to_compute(self._fields['payment_state'], self)
            let field = recs.class().get_field("payment_state")?.clone();
            recs.env()
                .add_to_compute(&odoo_orm::fields::field_key(&field.model_name, &field.name), recs)?;
        } else {
            if payment_state == "paid" || payment_state == "in_payment" {
                return Err(OdooError::user("You can't block a paid invoice."));
            }
            recs.set("payment_state", "blocked").await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `action_activate_currency(self)` (account_move.py:7214).
    pub(crate) async fn action_activate_currency(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let inactive = recs
            .recs("currency_id")
            .await?
            .filtered(|currency| Box::pin(async move { Ok(!currency.get("active").await?.is_truthy()) }))
            .await?;
        inactive.write(vals! {"active": true}).await?;
        Ok(v!({"type": "ir.actions.client", "tag": "reload"}).into())
    }
}

method! {
    /// `action_delete_duplicates(self)` (account_move.py:7221).
    pub(crate) async fn action_delete_duplicates(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for move_ in recs.iter() {
            move_.recs("duplicated_ref_ids").await?.unlink().await?;
        }
        Ok(Ret::None)
    }
}
