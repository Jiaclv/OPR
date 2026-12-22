//! The `compute_sql=` methods of `AccountMoveLine`
//! (`odoo/addons/account/models/account_move_line.py` lines 899-952 and
//! 1091-1142).
//!
//! The Python field machinery calls these with a table alias object whose
//! attribute access produces the aliased column SQL terms; the port takes the
//! alias name and builds the same terms with `SQL::identifier_sub`. Note that
//! the Rust ORM has no `compute_sql` attribute on `FieldDef` (SQL-computed
//! fields were dropped, see `models_read.rs`), so these methods are registered
//! for parity but never dispatched by the field machinery (see the status
//! file).

use odoo::prelude::*;

use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_orm::query::TableSQL;

use odoo_tools::sql::{SqlArg, SQL};

use super::helpers::rec_ids_value;

/// `table.<column>` — the aliased column term the Python `table` object
/// produced (the port takes the alias as a string).
fn table_column(table: &str, column: &str) -> OdooResult<SQL> {
    SQL::identifier_sub(table, column)
}

method! {
    /// `_compute_sql_consolidation_rate(self, table)` (account_move_line.py:899):
    /// the SQL expression of the `consolidation_rate` field (declared by the
    /// `res.currency.rate.consolidation.mixin`).
    pub async fn _compute_sql_consolidation_rate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        // The table alias (`table._make_alias` below needs the caller's `Query`).
        let _table: String = p.get("table", String::new())?;
        p.done()?;
        // Python: `currency_translation = self.env.context.get('currency_translation', 'current')`
        // (used to build the alias names after the join below).
        let _currency_translation = recs
            .env()
            .context()
            .get("currency_translation")
            .and_then(Value::as_str)
            .unwrap_or("current")
            .to_string();
        // Python: `if len(self.env.companies.currency_id) == 1: return SQL("1")`
        let companies = recs.env().companies().await?;
        if companies.recs("currency_id").await?.len() == 1 {
            return Ok(Ret::Value(Value::from("1")));
        }
        let date_from = recs.env().context().get("date_from").cloned().unwrap_or(Value::Bool(false));
        let date_to = recs.env().context().get("date_to").cloned().unwrap_or(Value::Bool(false));
        let cta_date_to = recs.env().context().get("cta_date_to").cloned().unwrap_or(Value::Bool(false));
        // Python: `rates, current = self.env['res.currency']._get_parsed_rates(
        //              self.env.companies - self.env.company, date_from, date_to,
        //              current_date=self.env.context.get('cta_date_to'))` — the SQL
        // fragments travel through the dynamic-call boundary as strings.
        let company = recs.env().company().await?;
        let other_companies = companies.difference(&company)?;
        let parsed_rates = recs
            .model("res.currency")
            .call(
                "_get_parsed_rates",
                &[rec_ids_value(&other_companies)?, date_from, date_to],
                &vals! {"current_date": cta_date_to},
            )
            .await?;
        let _ = parsed_rates;
        // Python from here on: `raw_rates_alias = table._make_alias(...)`,
        // `table._query.add_join(...)` and the `cta_alias` join below mutate the
        // caller's `Query` through the table object; the port carries the table
        // alias as a string, so the joins cannot be attached (and the
        // `consolidation_rate` field has no `compute_sql` slot anyway — see the
        // status file).
        todo!("TODO(port): account_move_line.py:910 joins the raw/cta rate tables on the table query (compute_sql machinery dropped)")
    }
}

method! {
    /// `_compute_sql_debit_converted(self, table)` (account_move_line.py:945):
    /// the SQL expression of `consolidation_debit`.
    pub async fn _compute_sql_debit_converted(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let table: String = p.get("table", String::new())?;
        p.done()?;
        let _ = recs;
        let sql = SQL::format(
            "(%s * %s)",
            [
                SqlArg::Sql(table_column(&table, "consolidation_rate")?),
                SqlArg::Sql(table_column(&table, "debit")?),
            ],
        )?;
        Ok(Ret::Value(Value::from(sql.to_string())))
    }
}

method! {
    /// `_compute_sql_credit_converted(self, table)` (account_move_line.py:948):
    /// the SQL expression of `consolidation_credit`.
    pub async fn _compute_sql_credit_converted(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let table: String = p.get("table", String::new())?;
        p.done()?;
        let _ = recs;
        let sql = SQL::format(
            "(%s * %s)",
            [
                SqlArg::Sql(table_column(&table, "consolidation_rate")?),
                SqlArg::Sql(table_column(&table, "credit")?),
            ],
        )?;
        Ok(Ret::Value(Value::from(sql.to_string())))
    }
}

method! {
    /// `_compute_sql_balance_converted(self, table)` (account_move_line.py:951):
    /// the SQL expression of `consolidation_balance`.
    pub async fn _compute_sql_balance_converted(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let table: String = p.get("table", String::new())?;
        p.done()?;
        let _ = recs;
        let sql = SQL::format(
            "(%s * %s)",
            [
                SqlArg::Sql(table_column(&table, "consolidation_rate")?),
                SqlArg::Sql(table_column(&table, "balance")?),
            ],
        )?;
        Ok(Ret::Value(Value::from(sql.to_string())))
    }
}

/// `_join_partial_summary_query(self, table)` (account_move_line.py:1091):
/// join the per-line partial-reconciliation summary up to `recon_limit` on
/// the query of ``table``, and return the joined alias. Python calls it on a
/// `TableSQL`-like table object; the port takes the [`TableSQL`].
///
/// Kept typed for the integrator: the `_compute_sql_*` methods receive the
/// table alias as a string (the port has no `compute_sql` machinery that
/// would hand them a `TableSQL`), so nothing calls this yet.
#[allow(dead_code)]
pub(crate) fn join_partial_summary_query(recs: &Records, table: &TableSQL) -> OdooResult<TableSQL> {
    // Python: `recon_limit = self.env.context.get('recon_limit'); assert recon_limit`
    let recon_limit = recs
        .env()
        .context()
        .get("recon_limit")
        .cloned()
        .unwrap_or(Value::Bool(false));
    if !recon_limit.is_truthy() {
        return Err(OdooError::internal("AssertionError: recon_limit"));
    }
    let partial_summary_alias = table.make_alias("partial_summary");
    // Python builds `SQL("""(...)""", recon_limit=recon_limit, base_line_id=table.id)` —
    // a named-parameter SQL whose `base_line_id` is a raw SQL term (the table's id
    // column). The port's `SQL::format_named` only takes `Value`s (which would quote
    // the SQL term), so the named placeholders are rewritten positionally with
    // `SqlArg::Sql` for the id column.
    let sql = SQL::format(
        r#"(
                SELECT COALESCE(-SUM(partial.amount), 0) as amount_to_date,
                       COALESCE(ROUND(-SUM(partial.debit_amount_currency), curr.decimal_places), 0) AS amount_currency_to_date
                  FROM account_partial_reconcile partial
                  JOIN res_currency curr ON curr.id = partial.debit_currency_id
                 WHERE partial.debit_move_id = %s
                   AND partial.max_date <= %s
              GROUP BY curr.id
           UNION ALL
                SELECT COALESCE(SUM(partial.amount), 0) as amount_to_date,
                       COALESCE(ROUND(SUM(partial.credit_amount_currency), curr.decimal_places), 0) AS amount_currency_to_date
                  FROM account_partial_reconcile partial
                  JOIN res_currency curr ON curr.id = partial.credit_currency_id
                 WHERE partial.credit_move_id = %s
                   AND partial.max_date <= %s
              GROUP BY curr.id
                )"#,
        [
            SqlArg::Sql(table.id()?),
            SqlArg::Value(recon_limit.clone()),
            SqlArg::Sql(table.id()?),
            SqlArg::Value(recon_limit.clone()),
        ],
    )?;
    table.query().add_join(
        "LEFT JOIN LATERAL",
        partial_summary_alias.alias().to_string(),
        Some(odoo_orm::query::TableOrName::Sql(sql)),
        SQL::new("TRUE")?,
    )?;
    Ok(partial_summary_alias)
}

method! {
    /// `_compute_sql_residual_at_date(self, table)` (account_move_line.py:1123),
    /// `@api.depends_context('recon_limit')`.
    pub async fn _compute_sql_residual_at_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let table: String = p.get("table", String::new())?;
        p.done()?;
        if !recs.env().context().get("recon_limit").map_or(false, Value::is_truthy) {
            // Python: `return table.amount_residual`
            let sql = table_column(&table, "amount_residual")?;
            return Ok(Ret::Value(Value::from(sql.to_string())));
        }
        // Python: `partial_summary_alias = self._join_partial_summary_query(table)` —
        // mutates `table._query` with a lateral join. The port carries the table
        // alias as a string through the dynamic-call boundary, so the join cannot
        // be attached here; the typed helper [`join_partial_summary_query`] is
        // ready for the integrator.
        todo!("TODO(port): account_move_line.py:1126 joins the partial summary on the table query (compute_sql machinery dropped; use join_partial_summary_query)")
    }
}

method! {
    /// `_compute_sql_residual_currency_at_date(self, table)` (account_move_line.py:1134),
    /// `@api.depends_context('recon_limit')`.
    pub async fn _compute_sql_residual_currency_at_date(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let table: String = p.get("table", String::new())?;
        p.done()?;
        if !recs.env().context().get("recon_limit").map_or(false, Value::is_truthy) {
            // Python: `return table.amount_residual_currency`
            let sql = table_column(&table, "amount_residual_currency")?;
            return Ok(Ret::Value(Value::from(sql.to_string())));
        }
        todo!("TODO(port): account_move_line.py:1137 joins the partial summary on the table query (compute_sql machinery dropped; use join_partial_summary_query)")
    }
}
