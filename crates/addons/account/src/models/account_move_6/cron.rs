//! The cron entry points of
//! `odoo/addons/account/models/account_move.py` lines 7297-7357 (unit
//! account-mdl-account_move_6): `_autopost_draft_entries` and
//! `_cron_account_move_send`.

use odoo::prelude::*;
use odoo_orm::fields_temporal::date_context_today;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::util::{call_value, rec_ids_value};

// ---------------------------------------------------------------------------
// _autopost_draft_entries (account_move.py:7301-7334)
// ---------------------------------------------------------------------------

method! {
    /// `_autopost_draft_entries(self, batch_size=100)`: this method is called
    /// from a cron job. It is used to post entries such as those created by
    /// the module account_asset and recurring entries created in `_post()`.
    /// (account_move.py:7301)
    pub(crate) async fn _autopost_draft_entries(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let batch_size: i64 = p.get("batch_size", 100)?;
        p.done()?;
        let today = date_context_today(recs, None).await?;
        let domain = v!([
            v!(["state", "=", "draft"]),
            v!(["date", "<=", Value::Date(today)]),
            v!(["auto_post", "!=", "no"]),
        ]);
        let moves = recs.search(&domain, 0, Some(batch_size), None).await?;
        let remaining = if (moves.len() as i64) < batch_size {
            moves.len() as i64
        } else {
            recs.search_count(&domain, None).await?
        };
        call_value(
            &recs.model("ir.cron"),
            "_commit_progress",
            &[],
            &vals! {"remaining": Value::Int(remaining)},
        )
        .await?;

        // try posting in batch
        match call_value(&moves, "_post", &[], &Object::new()).await {
            Ok(_) => {
                call_value(&recs.model("ir.cron"), "_commit_progress", &[Value::Int(moves.len() as i64)], &Object::new()).await?;
                return Ok(Ret::None);
            }
            // if at least one move cannot be posted, handle moves one by one
            Err(error) if error.is_user_error() => {
                call_value(&recs.model("ir.cron"), "_rollback_progress", &[], &Object::new()).await?;
            }
            Err(error) => return Err(error),
        }

        for move_ in moves.iter() {
            // move = move.try_lock_for_update().filtered_domain(domain)
            let locked = move_.try_lock_for_update(false, None).await?;
            let move_ = locked.filtered_domain(&odoo_domain_of(&domain)?).await?;
            if move_.is_empty() {
                continue;
            }
            match call_value(&move_, "_post", &[], &Object::new()).await {
                Ok(_) => {
                    call_value(&recs.model("ir.cron"), "_commit_progress", &[Value::Int(1)], &Object::new()).await?;
                }
                // except UserError as e:
                Err(error) if error.is_user_error() => {
                    call_value(&recs.model("ir.cron"), "_rollback_progress", &[], &Object::new()).await?;
                    // msg = _('The move could not be posted for the following reason: %(error_message)s',
                    //         error_message=e)
                    let msg = format!("The move could not be posted for the following reason: {error}");
                    call_value(&move_, "message_post", &[], &vals! {"body": msg, "message_type": "comment"}).await?;
                    move_.set("auto_post", "no").await?;
                    call_value(&recs.model("ir.cron"), "_commit_progress", &[Value::Int(1)], &Object::new()).await?;
                }
                Err(error) => return Err(error),
            }
        }
        Ok(Ret::None)
    }
}

/// The `Domain` object `filtered_domain` takes, built from the domain `Value`.
fn odoo_domain_of(domain: &Value) -> OdooResult<odoo_orm::domains::Domain> {
    odoo_orm::domains::Domain::new(domain)
}

// ---------------------------------------------------------------------------
// _cron_account_move_send (account_move.py:7337-7357)
// ---------------------------------------------------------------------------

method! {
    /// `_cron_account_move_send(self, job_count=10)` — `@api.model`: process
    /// invoices generation and sending asynchronously.
    ///
    /// :param job_count: maximum number of jobs to process if specified.
    ///     (account_move.py:7336)
    pub(crate) async fn _cron_account_move_send(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let job_count: i64 = p.get("job_count", 10)?;
        p.done()?;
        let domain = v!([
            v!(["sending_data", "!=", Value::Bool(false)]),
            v!(["state", "=", "posted"]),
        ]);
        let to_process = recs
            .search(
                &domain,
                0,
                Some(job_count),
                Some("date asc, invoice_date asc, sequence_number asc, id asc"),
            )
            .await?;
        let to_process = to_process.try_lock_for_update(false, None).await?;
        if to_process.is_empty() {
            return Ok(Ret::None);
        }

        call_value(
            &recs.model("account.move.send"),
            "_generate_and_send_invoices",
            &[rec_ids_value(&to_process)?],
            &vals! {"from_cron": true},
        )
        .await?;
        call_value(
            &recs.model("ir.cron"),
            "_commit_progress",
            &[Value::Int(to_process.len() as i64)],
            &vals! {"remaining": Value::Int(recs.search_count(&domain, None).await?)},
        )
        .await?;
        Ok(Ret::None)
    }
}
