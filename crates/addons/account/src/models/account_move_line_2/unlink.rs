//! The ondelete checks and `unlink` of `account.move.line` ported by this unit
//! (`odoo/addons/account/models/account_move_line.py` lines 2357-2423).
//!
//! `unlink` wraps its `super().unlink()` call in the context managers
//! `account.move._check_balanced` and `account.move._sync_dynamic_lines`
//! (other units); as in `crud_write.rs`, the guarded body sits behind a
//! `todo!()` for the integrator and the prologue is ported next to it.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::helpers::{ids_value, ret_value, IGNORE_TAX_LOCK_DATE};

method! {
    /// `_unlink_except_posted(self)` (account_move_line.py:2358) —
    /// `@api.ondelete(at_uninstall=False)`: Prevent deleting lines on posted
    /// entries.
    pub async fn _unlink_except_posted(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // if not self.env.context.get('force_delete'):
        if !recs.env().context().get("force_delete").is_some_and(Value::is_truthy) {
            // non_zero_lines = self.filtered(lambda l: l.balance or l.amount_currency)
            let non_zero_lines = recs
                .filtered(|l| {
                    Box::pin(async move {
                        Ok(l.get("balance").await?.is_truthy() || l.get("amount_currency").await?.is_truthy())
                    })
                })
                .await?;
            // restricted = non_zero_lines.move_id.filtered(lambda m: m.state == 'posted')
            let restricted = non_zero_lines
                .mapped_recs("move_id")
                .await?
                .filtered(|m| {
                    Box::pin(async move { Ok(m.get("state").await? == v!("posted")) })
                })
                .await?;
            // if restricted:
            if !restricted.is_empty() {
                return Err(OdooError::user(
                    "You can't delete a posted journal item. Don’t play games with your accounting \
                     records; reset the journal entry to draft before deleting it.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_prevent_automatic_line_deletion(self)` (account_move_line.py:2367) —
    /// `@api.ondelete(at_uninstall=False)`.
    pub async fn _prevent_automatic_line_deletion(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret> {
        let p = Params::new(args, kwargs);
        p.done()?;
        // if not self.env.context.get('dynamic_unlink'):
        if !recs.env().context().get("dynamic_unlink").is_some_and(Value::is_truthy) {
            for line in recs.iter() {
                // if line.display_type == 'tax' and line.move_id.line_ids.tax_ids:
                if line.get("display_type").await? == v!("tax")
                    && !line
                        .recs("move_id")
                        .await?
                        .recs("line_ids")
                        .await?
                        .mapped_recs("tax_ids")
                        .await?
                        .is_empty()
                {
                    return Err(OdooError::validation(
                        "You cannot delete a tax line as it would impact the tax report",
                    ));
                } else if line.get("display_type").await? == v!("payment_term") {
                    return Err(OdooError::validation(
                        "You cannot delete a payable/receivable line as it would not be consistent \
                         with the payment terms",
                    ));
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_except_hashed_entry_lines(self)` (account_move_line.py:2381) —
    /// `@api.ondelete(at_uninstall=False)`: Hashed entries are legally required
    /// to not be deleted. Lines belonging to a hashed (locked) entry should
    /// not be allowed to be deleted in order to protect the hash chain.
    pub async fn _except_hashed_entry_lines(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret> {
        let p = Params::new(args, kwargs);
        p.done()?;
        for line in recs.iter() {
            // if line.move_id.inalterable_hash:
            if line.recs("move_id").await?.get("inalterable_hash").await?.is_truthy() {
                return Err(OdooError::user(
                    "You cannot delete journal items belonging to a locked journal entry.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `unlink(self)` (account_move_line.py:2389).
    #[allow(unreachable_code, unused_assignments)]
    pub async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // if not self:
        //     return True
        if recs.is_empty() {
            return Ok(Ret::Value(v!(true)));
        }

        // self.remove_move_reconcile()
        //   (account_move_line.py:3549, unit account-mdl-account_move_line_3)
        recs.call("remove_move_reconcile", &[], &Object::new()).await?;

        // Check the lock date. (Only relevant if the move is posted and non zero lines)
        // non_zero_lines = self.filtered(lambda l: l.balance or l.amount_currency)
        let non_zero_lines = recs
            .filtered(|l| {
                Box::pin(async move {
                    Ok(l.get("balance").await?.is_truthy() || l.get("amount_currency").await?.is_truthy())
                })
            })
            .await?;

        // Lock dates
        // if self.env.context.get('ignore_tax_lock_date') is not _ignore_tax_lock_date:
        let ignore_tax_lock_date = recs.env().context().get("ignore_tax_lock_date").cloned();
        if ignore_tax_lock_date.as_ref() != Some(&IGNORE_TAX_LOCK_DATE()) {
            // moves_to_check = non_zero_lines.move_id.filtered(lambda m: m.state == 'posted')
            let moves_to_check = non_zero_lines
                .mapped_recs("move_id")
                .await?
                .filtered(|m| {
                    Box::pin(async move { Ok(m.get("state").await? == v!("posted")) })
                })
                .await?;
            // moves_to_check._check_fiscal_lock_dates()
            moves_to_check.call("_check_fiscal_lock_dates", &[], &Object::new()).await?;
            // self._check_tax_lock_date()
            recs.call("_check_tax_lock_date", &[], &Object::new()).await?;
        }

        // if not self._track_disabled():
        let track_disabled =
            ret_value(recs.call("_track_disabled", &[], &Object::new()).await?, "_track_disabled")?;
        if !track_disabled.is_truthy() {
            // Log changes to move lines on each move
            // tracked_fnames = [f for f in self._track_get_fields() if not self._fields[f].related]
            let tracked = ret_value(
                recs.call("_track_get_fields", &[], &Object::new()).await?,
                "_track_get_fields",
            )?;
            let tracked = Vec::<String>::from_value(&tracked)?;
            let mut tracked_fnames = Vec::with_capacity(tracked.len());
            for fname in tracked {
                let field = recs.class().get_field(&fname)?;
                if field.related.is_none() {
                    tracked_fnames.push(fname);
                }
            }
            // empty_line = self.browse()  # all falsy fields
            let empty_line = recs.browse(());
            // for line in self.filtered(lambda l: l.move_id.posted_before):  # Only lines with posted once move.
            for line in recs
                .filtered(|line| {
                    Box::pin(async move {
                        Ok(line.recs("move_id").await?.get("posted_before").await?.is_truthy())
                    })
                })
                .await?
                .iter()
            {
                // end_values={line.id: {fname: empty_line[fname] for fname in tracked_fnames}}
                let mut end_values = Object::new();
                let mut line_values = Object::new();
                for fname in &tracked_fnames {
                    // `empty_line[fname]`: the falsy value of the field
                    line_values.insert(fname.clone(), empty_line.get(fname).await?);
                }
                end_values.insert(line.id()?.to_value().to_string(), Value::Object(line_values));
                // body=_("Journal Item %s deleted", line._get_html_link(title=f"#{line.id}"))
                let html_link = ret_value(
                    line.call(
                        "_get_html_link",
                        &[],
                        &vals! {"title": Value::from(format!("#{}", line.id()?.to_value().to_string()))},
                    )
                    .await?,
                    "_get_html_link",
                )?
                .to_string();
                let body = format!("Journal Item {} deleted", html_link);
                let move_recs = line.recs("move_id").await?;
                // Python: `line.move_id._track_record(line, track_fnames=tracked_fnames,
                //     end_values=..., body=...)` — the record travels as its id, the
                // RPC convention of the dynamic calls.
                move_recs.call(
                    "_track_record",
                    &[ids_value(&line)],
                    &vals! {
                        "track_fnames": Value::from_vec(tracked_fnames.iter().map(|name| Value::from(name.as_str())).collect::<Vec<_>>()),
                        "end_values": Value::Object(end_values),
                        "body": body,
                    },
                )
                .await?;
                // fire now: one track / line, and avoid spurious issues with unlink
                // line._track_finalize()
                line.call("_track_finalize", &[], &Object::new()).await?;
            }
        }

        // move_container = {'records': self.move_id}
        //
        // Python:
        //     with self.move_id._check_balanced(move_container),\
        //          self.move_id._sync_dynamic_lines(move_container):
        //         res = super().unlink()
        //
        // INTEGRATOR: enter `self.move_id._check_balanced(move_container)`
        // (account_move.py:2969, unit account-mdl-account_move_3) and
        // `self.move_id._sync_dynamic_lines(move_container)` (account_move.py:3870,
        // unit account-mdl-account_move_4) around the super call below,
        // like the Python `with` statement does.
        todo!(
            "TODO(port): account_move_line.py:2419 uses account.move._check_balanced \
             (unit account-mdl-account_move_3) and account.move._sync_dynamic_lines \
             (unit account-mdl-account_move_4) as context managers around the body"
        );

        // ---- ported `with` body (unreachable until the integrator restores
        // the two context managers) ----
        // res = super().unlink()
        let res = cx.call_super(recs, args, kwargs).await?;
        // return res
        Ok(match res {
            Ret::None => Ret::Value(v!(true)),
            other => other,
        })
    }
}
