//! The outstanding-line widget actions and the review checkbox of
//! `odoo/addons/account/models/account_move.py` lines 7003-7034 (unit
//! account-mdl-account_move_6): `js_assign_outstanding_line`,
//! `js_remove_outstanding_partial`, `_remove_reconciliation_between_moves`
//! and `set_moves_checked`.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::util::call_value;

method! {
    /// `js_assign_outstanding_line(self, line_id)`: called by the 'payment'
    /// widget to reconcile a suggested journal item to the present invoice.
    ///
    /// :param line_id: The id of the line to reconcile with the current
    ///     invoice. (account_move.py:7003)
    pub(crate) async fn js_assign_outstanding_line(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let line_id: Value = p.get("line_id", Value::Bool(false))?;
        p.done()?;
        recs.ensure_one()?;
        let account_move_line = recs.model("account.move.line");
        let mut lines = account_move_line.browse(
            line_id.as_i64().map(Id::Db).map(|id| vec![id]).unwrap_or_default(),
        );
        // lines += self.line_ids.filtered(
        //     lambda line: line.account_id == lines[0].account_id and not line.reconciled)
        let reference_account = lines.at(0)?.recs("account_id").await?;
        let matching = recs
            .recs("line_ids")
            .await?
            .filtered(|line| {
                let reference_account = reference_account.clone();
                Box::pin(async move {
                    Ok(line.recs("account_id").await? == reference_account
                        && !line.get("reconciled").await?.is_truthy())
                })
            })
            .await?;
        lines = lines.concat_one(&matching)?;
        // return lines.reconcile()
        let result = call_value(&lines, "reconcile", &[], &Object::new()).await?;
        Ok(result.into())
    }
}

method! {
    /// `js_remove_outstanding_partial(self, partial_id)`: called by the
    /// 'payment' widget to remove a reconciled entry to the present invoice.
    ///
    /// :param partial_id: The id of an existing partial reconciled with the
    ///     current invoice. (account_move.py:7014)
    pub(crate) async fn js_remove_outstanding_partial(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let partial_id: Value = p.get("partial_id", Value::Bool(false))?;
        p.done()?;
        recs.ensure_one()?;
        let partial = recs.model("account.partial.reconcile").browse(
            partial_id.as_i64().map(Id::Db).map(|id| vec![id]).unwrap_or_default(),
        );
        // (partial.credit_move_id + partial.debit_move_id).move_id
        //     ._remove_reconciliation_between_moves()
        let moves = partial
            .recs("credit_move_id")
            .await?
            .concat_one(&partial.recs("debit_move_id").await?)?
            .recs("move_id")
            .await?;
        call_value(&moves, "_remove_reconciliation_between_moves", &[], &Object::new()).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_remove_reconciliation_between_moves(self)`: undo the reconciliation
    /// between the journal entries in self, on every account, while keeping
    /// the reconciliation of these entries with any other journal entry.
    /// (account_move.py:7023)
    pub(crate) async fn _remove_reconciliation_between_moves(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // self.env['account.partial.reconcile'].search([
        //     ('debit_move_id.move_id', 'in', self.ids),
        //     ('credit_move_id.move_id', 'in', self.ids),
        // ]).unlink()
        let ids = super::util::ids_param(recs)?;
        let partials = recs.model("account.partial.reconcile").search(
            &v!([
                v!(["debit_move_id.move_id", "in", ids.clone()]),
                v!(["credit_move_id.move_id", "in", ids]),
            ]),
            0,
            None,
            None,
        )
        .await?;
        partials.unlink().await?;
        Ok(Ret::None)
    }
}

method! {
    /// `set_moves_checked(self, is_checked=True)`: set the review state of
    /// every posted move. (account_move.py:7032)
    pub(crate) async fn set_moves_checked(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let is_checked: bool = p.get("is_checked", true)?;
        p.done()?;
        let posted = recs
            .filtered(|m| Box::pin(async move { Ok(m.get("state").await?.as_str() == Some("posted")) }))
            .await?;
        for move_ in posted.iter() {
            move_.set("review_state", if is_checked { "reviewed" } else { "todo" }).await?;
        }
        Ok(Ret::None)
    }
}
