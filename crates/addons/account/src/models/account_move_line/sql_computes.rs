//! The `compute_sql=` methods of `AccountMoveLine`
//! (`odoo/addons/account/models/account_move_line.py` lines 899-952 and
//! 1091-1142).
//!
//! The Python field machinery calls these with the `TableSQL` whose attribute
//! access produces the column SQL terms (through the fields' own `to_sql`),
//! and whose `_make_alias` / `_query.add_join` attach joins to the query being
//! built; the port passes the table as a token (`TableSQL::from_token`), read
//! back below, and the fields declare the methods with `FieldDef::compute_sql`.

use odoo::prelude::*;

use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_orm::query::{TableOrName, TableSQL};

use odoo_tools::sql::{SqlArg, SQL};

use super::helpers::rec_ids_value;

/// The table argument of a `compute_sql` method (`(self, table)`), taken
/// back from its token.
fn table_of(args: &[Value], kwargs: &Object) -> OdooResult<TableSQL> {
    let mut p = Params::new(args, kwargs);
    let table_value: Value = p.get("table", Value::Null)?;
    p.done()?;
    TableSQL::from_token(&table_value)
}

/// The SQL of a `compute_sql` method packed as the `[sql, params]` pair the
/// field machinery expects.
fn sql_ret(sql: SQL) -> Ret {
    let (sql, params) = sql.sql_tuple();
    Ret::Value(v!([sql, v!(params)]))
}

method! {
    /// `_compute_sql_consolidation_rate(self, table)` (account_move_line.py:899):
    /// the SQL expression of the `consolidation_rate` field (declared by the
    /// `res.currency.rate.consolidation.mixin`).
    pub async fn _compute_sql_consolidation_rate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let table = table_of(args, kwargs)?;
        // Python: `currency_translation = self.env.context.get('currency_translation', 'current')`
        let currency_translation = recs
            .env()
            .context()
            .get("currency_translation")
            .and_then(Value::as_str)
            .unwrap_or("current")
            .to_string();
        // Python: `if len(self.env.companies.currency_id) == 1: return SQL("1")`
        let companies = recs.env().companies().await?;
        if companies.recs("currency_id").await?.len() == 1 {
            return Ok(sql_ret(SQL::new("1")?));
        }
        let date_from = recs.env().context().get("date_from").cloned().unwrap_or(Value::Bool(false));
        let date_to = recs.env().context().get("date_to").cloned().unwrap_or(Value::Bool(false));
        let cta_date_to = recs.env().context().get("cta_date_to").cloned().unwrap_or(Value::Bool(false));
        // Python: `rates, current = self.env['res.currency']._get_parsed_rates(
        //              self.env.companies - self.env.company, date_from, date_to,
        //              current_date=self.env.context.get('cta_date_to'))` — the
        // dynamic call answers `[rates, current]` (unit account-mdl-res_currency).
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
        let Ret::Value(parsed_rates) = parsed_rates else {
            return Err(OdooError::internal("res.currency._get_parsed_rates did not return [rates, current]"));
        };
        let parts = parsed_rates.as_slice().unwrap_or(&[]);
        let (rates, current) = match parts {
            [rates, current] => (rates.clone(), current.clone()),
            _ => return Err(OdooError::internal("res.currency._get_parsed_rates did not return [rates, current]")),
        };

        // Python: `raw_rates_alias = table._make_alias(f'raw_{currency_translation}')`
        //         `raw_rates_table = SQL("(SELECT %s::jsonb AS current)", current)`
        //         `table._query.add_join(kind='JOIN', alias=raw_rates_alias, table=raw_rates_table, condition=SQL("TRUE"))`
        let raw_rates_alias = table.make_alias(&format!("raw_{currency_translation}"));
        let raw_rates_table = SQL::format(
            "(SELECT %s::jsonb AS current)",
            [SqlArg::Value(Value::Str(odoo_tools::misc::hash::py_json_dumps(&current)?))],
        )?;
        table.query().add_join("JOIN", raw_rates_alias.clone(), Some(TableOrName::Sql(raw_rates_table)), SQL::new("TRUE")?)?;
        // Python: `current_rate = SQL("(%s->>(%s::text))::numeric", raw_rates_alias.current, table.company_id)`
        let company_id = table.get_field_sql("company_id").await?;
        let current_rate = SQL::format(
            "(%s->>(%s::text))::numeric",
            [SqlArg::Sql(raw_rates_alias.get("current")?), SqlArg::Sql(company_id.clone())],
        )?;
        if currency_translation != "cta" {
            return Ok(sql_ret(SQL::format("COALESCE(%s, 1)", [SqlArg::Sql(current_rate)])?));
        }

        // Python: the cta periods table, joined on the company and the date
        let cta_alias = table.make_alias(&currency_translation);
        let cta_table = SQL::format(
            r#"(
                SELECT period.company_id,
                       period.date_from + rate.index::int - 1 AS date,
                       rate.value AS historical,
                       period.average,
                       period.retained
                  FROM jsonb_to_recordset(%s::jsonb) AS period(company_id int, date_from date, average numeric, retained numeric, historical numeric[]),
                       unnest(period.historical) WITH ORDINALITY AS rate(value, index)
            )"#,
            [SqlArg::Value(Value::Str(odoo_tools::misc::hash::py_json_dumps(&rates)?))],
        )?;
        let cta_condition = SQL::format(
            "%s = %s AND %s = %s",
            [
                SqlArg::Sql(cta_alias.get("company_id")?),
                SqlArg::Sql(company_id),
                SqlArg::Sql(cta_alias.get("date")?),
                SqlArg::Sql(table.get_field_sql("date").await?),
            ],
        )?;
        table.query().add_join("LEFT JOIN", cta_alias.clone(), Some(TableOrName::Sql(cta_table)), cta_condition)?;
        // Python: `account_type=table.account_id.account_type`
        let account_type = table.get_path_sql("account_id.account_type").await?;
        Ok(sql_ret(SQL::format(
            r#"COALESCE(CASE
                   WHEN %s = 'equity' THEN %s
                   WHEN %s = 'equity_retained' THEN %s
                   WHEN %s LIKE ANY (ARRAY['income%%', 'expense%%', 'equity_unaffected']) THEN %s
               END, %s, 1)"#,
            [
                SqlArg::Sql(account_type.clone()),
                SqlArg::Sql(cta_alias.get("historical")?),
                SqlArg::Sql(account_type.clone()),
                SqlArg::Sql(cta_alias.get("retained")?),
                SqlArg::Sql(account_type),
                SqlArg::Sql(cta_alias.get("average")?),
                SqlArg::Sql(current_rate),
            ],
        )?))
    }
}

method! {
    /// `_compute_sql_debit_converted(self, table)` (account_move_line.py:945):
    /// `SQL("(%s * %s)", table.consolidation_rate, table.debit)` — the SQL
    /// expression of `consolidation_debit`.
    pub async fn _compute_sql_debit_converted(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let table = table_of(args, kwargs)?;
        Ok(sql_ret(SQL::format(
            "(%s * %s)",
            [SqlArg::Sql(table.get_field_sql("consolidation_rate").await?), SqlArg::Sql(table.get_field_sql("debit").await?)],
        )?))
    }
}

method! {
    /// `_compute_sql_credit_converted(self, table)` (account_move_line.py:948):
    /// the SQL expression of `consolidation_credit`.
    pub async fn _compute_sql_credit_converted(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let table = table_of(args, kwargs)?;
        Ok(sql_ret(SQL::format(
            "(%s * %s)",
            [SqlArg::Sql(table.get_field_sql("consolidation_rate").await?), SqlArg::Sql(table.get_field_sql("credit").await?)],
        )?))
    }
}

method! {
    /// `_compute_sql_balance_converted(self, table)` (account_move_line.py:951):
    /// the SQL expression of `consolidation_balance`.
    pub async fn _compute_sql_balance_converted(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let table = table_of(args, kwargs)?;
        Ok(sql_ret(SQL::format(
            "(%s * %s)",
            [SqlArg::Sql(table.get_field_sql("consolidation_rate").await?), SqlArg::Sql(table.get_field_sql("balance").await?)],
        )?))
    }
}

/// `_join_partial_summary_query(self, table)` (account_move_line.py:1091):
/// join the per-line partial-reconciliation summary up to `recon_limit` on
/// the query of ``table``, and return the joined alias.
pub(crate) fn join_partial_summary_query(recs: &Records, table: &TableSQL) -> OdooResult<TableSQL> {
    // Python: `recon_limit = self.env.context.get('recon_limit'); assert recon_limit`
    let recon_limit = recs.env().context().get("recon_limit").cloned().unwrap_or(Value::Bool(false));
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
            SqlArg::Value(recon_limit),
        ],
    )?;
    table.query().add_join(
        "LEFT JOIN LATERAL",
        partial_summary_alias.alias().to_string(),
        Some(TableOrName::Sql(sql)),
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
        let table = table_of(args, kwargs)?;
        if !recs.env().context().get("recon_limit").map_or(false, Value::is_truthy) {
            // Python: `return table.amount_residual`
            return Ok(sql_ret(table.get_field_sql("amount_residual").await?));
        }
        // Python: `partial_summary_alias = self._join_partial_summary_query(table)`
        let partial_summary_alias = join_partial_summary_query(recs, &table)?;
        Ok(sql_ret(SQL::format(
            "(%s + COALESCE(%s, 0.0))",
            [SqlArg::Sql(table.get_field_sql("balance").await?), SqlArg::Sql(partial_summary_alias.get("amount_to_date")?)],
        )?))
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
        let table = table_of(args, kwargs)?;
        if !recs.env().context().get("recon_limit").map_or(false, Value::is_truthy) {
            // Python: `return table.amount_residual_currency`
            return Ok(sql_ret(table.get_field_sql("amount_residual_currency").await?));
        }
        let partial_summary_alias = join_partial_summary_query(recs, &table)?;
        Ok(sql_ret(SQL::format(
            "%s + COALESCE(%s, 0.0)",
            [SqlArg::Sql(table.get_field_sql("amount_currency").await?), SqlArg::Sql(partial_summary_alias.get("amount_currency_to_date")?)],
        )?))
    }
}
