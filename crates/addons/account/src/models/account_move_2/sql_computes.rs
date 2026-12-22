//! The `compute_sql=` methods of `AccountMove`
//! (`odoo/addons/account/models/account_move.py` lines 879-901, 1386-1394).
//!
//! The Python field machinery calls these with the `TableSQL` whose attribute
//! access produces the column SQL terms (through the fields' own `to_sql`);
//! the port passes the table as a token (`TableSQL::from_token`), read back
//! below, and the fields declare the methods with `FieldDef::compute_sql`.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_orm::query::TableSQL;
use odoo_tools::sql::{SqlArg, SQL};

/// The table argument of a `compute_sql` method (`(self, table)`), taken
/// back from its token, and its SQL packed as the `[sql, params]` pair the
/// field machinery expects.
fn table_of(args: &[Value], kwargs: &Object) -> OdooResult<TableSQL> {
    let mut p = Params::new(args, kwargs);
    let table_value: Value = p.get("table", Value::Null)?;
    p.done()?;
    TableSQL::from_token(&table_value)
}

fn sql_ret(sql: SQL) -> Ret {
    let (sql, params) = sql.sql_tuple();
    Ret::Value(v!([sql, v!(params)]))
}

method! {
    /// `_compute_sql_move_sent_values(self, table)` (account_move.py:879):
    /// the SQL expression of `move_sent_values` —
    /// `SQL("CASE WHEN %s THEN 'sent' ELSE 'not_sent' END", table.is_move_sent)`.
    pub async fn _compute_sql_move_sent_values(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let table = table_of(args, kwargs)?;
        let is_move_sent = table.get_field_sql("is_move_sent").await?;
        Ok(sql_ret(SQL::format(
            "CASE WHEN %s THEN 'sent' ELSE 'not_sent' END",
            [SqlArg::Sql(is_move_sent)],
        )?))
    }
}

method! {
    /// `_compute_sql_sanitize_payment_reference(self, table)` (account_move.py:896):
    /// the SQL expression of `sanitize_payment_reference` —
    /// `SQL("regexp_replace(COALESCE(%(payment_ref)s, %(ref)s, ''), '[^a-zA-Z0-9]', '', 'g')",
    /// payment_ref=table.payment_reference, ref=table.ref)`.
    pub async fn _compute_sql_sanitize_payment_reference(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let table = table_of(args, kwargs)?;
        let payment_ref = table.get_field_sql("payment_reference").await?;
        let reference = table.get_field_sql("ref").await?;
        // the named placeholders of the Python take the same terms positionally
        Ok(sql_ret(SQL::format(
            "regexp_replace(COALESCE(%s, %s, ''), '[^a-zA-Z0-9]', '', 'g')",
            [SqlArg::Sql(payment_ref), SqlArg::Sql(reference)],
        )?))
    }
}

method! {
    /// `_compute_sql_status_in_payment(self, table)` (account_move.py:1386):
    /// the SQL expression of `status_in_payment` (the Python source carries a
    /// `# TODO not the same logic as the compute?` comment).
    pub async fn _compute_sql_status_in_payment(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let table = table_of(args, kwargs)?;
        // TODO not the same logic as the compute?
        let state = table.get_field_sql("state").await?;
        let payment_state = table.get_field_sql("payment_state").await?;
        Ok(sql_ret(SQL::format(
            "CASE\n            WHEN %s = 'draft' THEN 'draft'\n            WHEN %s = 'cancel' THEN 'cancel'\n            ELSE %s\n            END",
            [SqlArg::Sql(state.clone()), SqlArg::Sql(state), SqlArg::Sql(payment_state)],
        )?))
    }
}
