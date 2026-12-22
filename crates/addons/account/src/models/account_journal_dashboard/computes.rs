//! The compute methods of the dashboard fields, in
//! `odoo/addons/account/models/account_journal_dashboard.py` lines 41-87:
//! `_compute_current_statement_balance`, `_compute_last_bank_statement`,
//! `_kanban_dashboard` and `_kanban_dashboard_graph`
//! (unit account-mdl-account_journal_dashboard).

use std::collections::HashMap;

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_tools::sql::{CursorSqlExt, SqlArg, SQL};

use super::helpers::{db_id, id_value, json_dumps, ret_value, ids_param};
use super::queries::bank_running_balance;

// ---------------------------------------------------------------------------
// `_compute_current_statement_balance` (account_journal_dashboard.py:41-45)
// ---------------------------------------------------------------------------

method! {
    /// `_compute_current_statement_balance(self)` (the compute of
    /// ``current_statement_balance`` and ``has_statement_lines``; technical
    /// fields used to avoid computing the value multiple times).
    pub(crate) async fn _compute_current_statement_balance(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let balances = bank_running_balance(recs).await?;
        for journal in recs.iter() {
            let journal_id = db_id(&journal.id()?)?;
            // Python unpacks `query_result.get(journal.id)` — a missing entry
            // raises TypeError
            let (has_statement_lines, balance) = balances.get(&journal_id).ok_or_else(|| {
                OdooError::internal(format!(
                    "TypeError: cannot unpack non-sequence NoneType (no running balance for journal {journal_id})"
                ))
            })?;
            journal.set("has_statement_lines", Value::Bool(*has_statement_lines)).await?;
            journal.set("current_statement_balance", Value::from(*balance)).await?;
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `_compute_last_bank_statement` (account_journal_dashboard.py:47-64)
// ---------------------------------------------------------------------------

method! {
    /// `_compute_last_bank_statement(self)` (the compute of
    /// ``last_statement_id``).
    pub(crate) async fn _compute_last_bank_statement(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let sql = SQL::format(
            r#"
            SELECT journal.id, statement.id
              FROM account_journal journal
         LEFT JOIN LATERAL (
                      SELECT id, company_id
                        FROM account_bank_statement
                       WHERE journal_id = journal.id
                         AND first_line_index IS NOT NULL
                    ORDER BY first_line_index DESC
                       LIMIT 1
                   ) statement ON TRUE
             WHERE journal.id = ANY(%s)
               AND statement.company_id = ANY(%s)
        "#,
            [
                SqlArg::Value(ids_param(recs)?),
                SqlArg::Value(Value::from_vec(
                    recs.env().companies().await?.int_ids()?.into_iter().map(Value::Int).collect::<Vec<_>>(),
                )),
            ],
        )?;
        let cr = recs.env().cr();
        cr.execute_sql(&sql).await?;
        let mut last_statements: HashMap<i64, i64> = HashMap::new();
        for row in cr.fetchall().await? {
            if let (Some(journal_id), Some(statement_id)) =
                (row.first().and_then(Value::as_i64), row.get(1).and_then(Value::as_i64))
            {
                last_statements.insert(journal_id, statement_id);
            }
        }
        for journal in recs.iter() {
            let journal_id = db_id(&journal.id()?)?;
            // self.env['account.bank.statement'].browse(last_statements.get(journal.id))
            let statement = recs
                .model("account.bank.statement")
                .browse(last_statements.get(&journal_id).map(|id| vec![Id::Db(*id)]).unwrap_or_default());
            journal.set("last_statement_id", id_value(&statement)?).await?;
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `_kanban_dashboard` (account_journal_dashboard.py:66-69)
// ---------------------------------------------------------------------------

method! {
    /// `_kanban_dashboard(self)` (the compute of ``kanban_dashboard``).
    pub(crate) async fn _kanban_dashboard(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let dashboard_data = ret_value(
            recs.call("_get_journal_dashboard_data_batched", &[], &Object::new()).await?,
            "_get_journal_dashboard_data_batched",
        )
        .await?;
        for journal in recs.iter() {
            let journal_id = db_id(&journal.id()?)?;
            // dashboard_data[journal.id] — built for every journal above, so a
            // missing entry is a KeyError like in Python
            let entry = dashboard_data
                .as_object()
                .and_then(|data| data.get(&journal_id.to_string()))
                .ok_or_else(|| OdooError::internal(format!("KeyError: {journal_id}")))?;
            journal.set("kanban_dashboard", json_dumps(entry)?).await?;
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `_kanban_dashboard_graph` (account_journal_dashboard.py:71-87)
// ---------------------------------------------------------------------------

method! {
    /// `_kanban_dashboard_graph(self)` (the compute of
    /// ``kanban_dashboard_graph``).
    pub(crate) async fn _kanban_dashboard_graph(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let bank_cash_journals = recs
            .filtered(|journal| {
                Box::pin(async move {
                    let journal_type = journal.get("type").await?.to_string();
                    Ok(matches!(journal_type.as_str(), "bank" | "cash" | "credit"))
                })
            })
            .await?;
        let bank_cash_graph_datas = ret_value(
            bank_cash_journals
                .call("_get_bank_cash_graph_data", &[], &Object::new())
                .await?,
            "_get_bank_cash_graph_data",
        )
        .await?;
        for journal in bank_cash_journals.iter() {
            let journal_id = db_id(&journal.id()?)?;
            let data = bank_cash_graph_datas
                .as_object()
                .and_then(|data| data.get(&journal_id.to_string()))
                .ok_or_else(|| OdooError::internal(format!("KeyError: {journal_id}")))?;
            journal.set("kanban_dashboard_graph", json_dumps(data)?).await?;
        }

        let sale_purchase_journals = recs
            .filtered(|journal| {
                Box::pin(async move {
                    let journal_type = journal.get("type").await?.to_string();
                    Ok(matches!(journal_type.as_str(), "sale" | "purchase"))
                })
            })
            .await?;
        let sale_purchase_graph_journals = sale_purchase_journals
            .filtered(|journal| {
                Box::pin(async move { Ok(!journal.get("disable_dashboard_graph").await?.is_truthy()) })
            })
            .await?;

        if !sale_purchase_graph_journals.is_empty() {
            let sale_purchase_graph_datas = ret_value(
                sale_purchase_graph_journals
                    .call("_get_sale_purchase_graph_data", &[], &Object::new())
                    .await?,
                "_get_sale_purchase_graph_data",
            )
            .await?;
            for journal in sale_purchase_graph_journals.iter() {
                let journal_id = db_id(&journal.id()?)?;
                let data = sale_purchase_graph_datas
                    .as_object()
                    .and_then(|data| data.get(&journal_id.to_string()))
                    .ok_or_else(|| OdooError::internal(format!("KeyError: {journal_id}")))?;
                journal.set("kanban_dashboard_graph", json_dumps(data)?).await?;
            }
        }
        // (sale_purchase_journals - sale_purchase_graph_journals).kanban_dashboard_graph = False
        let without_graph = sale_purchase_journals.difference(&sale_purchase_graph_journals)?;
        without_graph.set("kanban_dashboard_graph", Value::Bool(false)).await?;
        // (self - bank_cash_journals - sale_purchase_journals).kanban_dashboard_graph = False
        let other_journals = recs
            .difference(&bank_cash_journals)?
            .difference(&sale_purchase_journals)?;
        other_journals.set("kanban_dashboard_graph", Value::Bool(false)).await?;
        Ok(Ret::None)
    }
}
