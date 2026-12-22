//! The `compute_sql=` methods of `AccountMove`
//! (`odoo/addons/account/models/account_move.py` lines 879-901, 1386-1394).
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
use odoo_tools::sql::{SqlArg, SQL};

/// `table.<column>` — the aliased column term the Python `table` object
/// produced.
fn table_column(table: &str, column: &str) -> OdooResult<SQL> {
    SQL::identifier_sub(table, column)
}

method! {
    /// `_compute_sql_move_sent_values(self, table)` (account_move.py:879):
    /// the SQL expression of `move_sent_values`.
    pub async fn _compute_sql_move_sent_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let table: String = p.get("table", String::new())?;
        p.done()?;
        let _ = recs;
        let sql = SQL::format(
            "CASE WHEN %s THEN 'sent' ELSE 'not_sent' END",
            [SqlArg::Sql(table_column(&table, "is_move_sent")?)],
        )?;
        Ok(Ret::Value(Value::from(sql.to_string())))
    }
}

method! {
    /// `_compute_sql_sanitize_payment_reference(self, table)` (account_move.py:896):
    /// the SQL expression of `sanitize_payment_reference`.
    pub async fn _compute_sql_sanitize_payment_reference(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let table: String = p.get("table", String::new())?;
        p.done()?;
        let _ = recs;
        let sql = SQL::format_named(
            "regexp_replace(COALESCE(%(payment_ref)s, %(ref)s, ''), '[^a-zA-Z0-9]', '', 'g')",
            &vals! {
                "payment_ref": table_column(&table, "payment_reference")?.to_string(),
                "ref": table_column(&table, "ref")?.to_string(),
            },
        )?;
        Ok(Ret::Value(Value::from(sql.to_string())))
    }
}

method! {
    /// `_compute_sql_status_in_payment(self, table)` (account_move.py:1386):
    /// the SQL expression of `status_in_payment` (the Python source carries a
    /// `# TODO not the same logic as the compute?` comment).
    pub async fn _compute_sql_status_in_payment(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let table: String = p.get("table", String::new())?;
        p.done()?;
        let _ = recs;
        // TODO not the same logic as the compute?
        let state = table_column(&table, "state")?;
        let payment_state = table_column(&table, "payment_state")?;
        let sql = SQL::format(
            "CASE\n            WHEN %s = 'draft' THEN 'draft'\n            WHEN %s = 'cancel' THEN 'cancel'\n            ELSE %s\n            END",
            [
                SqlArg::Sql(state.clone()),
                SqlArg::Sql(state),
                SqlArg::Sql(payment_state),
            ],
        )?;
        Ok(Ret::Value(Value::from(sql.to_string())))
    }
}
