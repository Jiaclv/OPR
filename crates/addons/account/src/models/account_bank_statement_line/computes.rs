//! Port of `odoo/addons/account/models/account_bank_statement_line.py`
//! lines 163-333: the compute, search and constraint methods of
//! `AccountBankStatementLine` (unit account-mdl-account_bank_statement_line).

use odoo::prelude::*;

use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;
use odoo_tools::bank_account_number::normalize_account_number;
use odoo_tools::sql::{CursorSqlExt, SQL, SqlArg};

use super::helpers::{
    currency_convert, currency_is_zero, get_statement_line_residual_amounts_impl, seek_for_lines_impl,
};
use super::{m2o_id_value, origin_id_of, MAXINT};

// ---------------------------------------------------------------------------
// COMPUTE METHODS (account_bank_statement_line.py:163-333).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_compute_amount_currency(self)` (account_bank_statement_line.py:168).
    pub async fn _compute_amount_currency(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for st_line in recs.iter() {
            let foreign_currency = st_line.recs("foreign_currency_id").await?;
            if foreign_currency.is_empty() {
                st_line.set("amount_currency", Value::Bool(false)).await?;
            } else {
                let date = st_line.get("date").await?;
                let amount_currency = st_line.get("amount_currency").await?;
                if date.is_truthy() && !amount_currency.is_truthy() {
                    // only convert if it hasn't been set already
                    let converted = currency_convert(
                        &st_line.recs("currency_id").await?,
                        st_line.get("amount").await?.to_f64().ok_or_else(|| {
                            OdooError::internal("statement line amount is not a float")
                        })?,
                        &foreign_currency,
                        &st_line.recs("company_id").await?,
                        &date,
                    )
                    .await?;
                    st_line.set("amount_currency", Value::from(converted)).await?;
                }
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_currency_id(self)` (account_bank_statement_line.py:182):
    /// the journal currency, falling back on the company one.
    pub async fn _compute_currency_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for st_line in recs.iter() {
            let journal_currency = st_line.recs("journal_id").await?.recs("currency_id").await?;
            let company_currency = st_line.recs("company_id").await?.recs("currency_id").await?;
            let currency = if journal_currency.is_empty() { company_currency } else { journal_currency };
            st_line.set("currency_id", m2o_id_value(&currency)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_running_balance(self)` (account_bank_statement_line.py:186).
    ///
    /// It looks back to find the latest statement and uses its balance_start as
    /// an anchor point for calculation, so that the running balance is always
    /// relative to the latest statement. In this way we do not need to calculate
    /// the running balance for all statement lines every time.
    /// If there are statements inside the computed range, their balance_start has
    /// priority over calculated balance.
    /// we have to compute running balance for draft lines because they are visible
    /// and also the user can split on that lines, but their balance should be the
    /// same as previous posted line
    /// we do the same for the canceled lines, in order to keep using them as
    /// anchor points
    pub async fn _compute_running_balance(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `record_by_id = {x.id: x for x in self}`
        let mut record_by_id: std::collections::HashMap<odoo_orm::identifiers::Id, Records> =
            std::collections::HashMap::new();
        for x in recs.iter() {
            record_by_id.insert(x.id()?, x);
        }
        // Python: `company2children = {company: search([('id', 'child_of', company.id)])
        //          for company in self.journal_id.company_id}`
        let mut company2children: Vec<(Records, Records)> = Vec::new();
        for company in recs.mapped_recs("journal_id").await?.recs("company_id").await?.iter() {
            let children = recs
                .model("res.company")
                .search(&v!([v!(["id", "child_of", m2o_id_value(&company)])]), 0, None, None)
                .await?;
            company2children.push((company, children));
        }
        for journal in recs.mapped_recs("journal_id").await?.iter() {
            let journal_clone = journal.clone();
            let journal_lines_indexes = recs
                .filtered(|line| {
                    let journal = journal_clone.clone();
                    Box::pin(async move { Ok(line.recs("journal_id").await? == journal) })
                })
                .await?
                .sorted(Some("internal_index"), false)
                .await?
                .mapped("internal_index")
                .await?;
            let min_index = journal_lines_indexes.first().ok_or_else(|| {
                OdooError::internal("no statement line of the journal in the computed set")
            })?;
            let max_index = journal_lines_indexes.last().unwrap();

            // Find the oldest index for each journal.
            recs.model("account.bank.statement")
                .flush_model(Some(&["first_line_index", "journal_id", "balance_start"]))
                .await?;
            let cr = recs.env().cr();
            cr.execute(
                "
                    SELECT first_line_index, COALESCE(balance_start, 0.0)
                    FROM account_bank_statement
                    WHERE
                        first_line_index < %s
                        AND journal_id = %s
                    ORDER BY first_line_index DESC
                    LIMIT 1
                ",
                &[
                    if min_index.is_truthy() { min_index.clone() } else { v!("") },
                    journal.ids()[0].to_value(),
                ],
            )
            .await?;
            let mut current_running_balance = 0.0f64;
            let mut extra_clause = SQL::new("")?;
            if let Some(row) = cr.fetchone().await? {
                let starting_index = row.first().cloned().unwrap_or(Value::Null);
                current_running_balance = row.get(1).and_then(Value::as_f64).unwrap_or(0.0);
                extra_clause = SQL::format("AND st_line.internal_index >= %s", [SqlArg::Value(starting_index)])?;
            }

            recs.flush_model(Some(&["amount", "move_id", "statement_id", "journal_id", "internal_index"]))
                .await?;
            recs.model("account.bank.statement")
                .flush_model(Some(&["first_line_index", "balance_start"]))
                .await?;
            recs.model("account.move").flush_model(Some(&["state"])).await?;
            let journal_company = journal.recs("company_id").await?;
            let children = company2children
                .iter()
                .find(|(company, _)| *company == journal_company)
                .map(|(_, children)| children)
                .ok_or_else(|| OdooError::internal("the journal's company has no computed children"))?;
            let sql = SQL::format(
                "
                    SELECT
                        st_line.id,
                        st_line.amount,
                        st.first_line_index = st_line.internal_index AS is_anchor,
                        COALESCE(st.balance_start, 0.0),
                        move.state
                    FROM account_bank_statement_line st_line
                    JOIN account_move move ON move.id = st_line.move_id
                    LEFT JOIN account_bank_statement st ON st.id = st_line.statement_id
                    WHERE
                        st_line.internal_index <= %s
                        AND st_line.journal_id = %s
                        AND st_line.company_id = ANY(%s)
                        %s
                    ORDER BY st_line.internal_index
                ",
                [
                    SqlArg::Value(if max_index.is_truthy() { max_index.clone() } else { v!("") }),
                    SqlArg::Value(journal.ids()[0].to_value()),
                    SqlArg::Value(Value::from_vec(super::ids_list_value_of(children))),
                    SqlArg::Sql(extra_clause),
                ],
            )?;
            cr.execute_sql(&sql).await?;
            // Python: `pending_items = self`
            let mut pending_items = recs.clone();
            for row in cr.fetchall().await? {
                let st_line_id = row.first().and_then(Value::as_i64).ok_or_else(|| {
                    OdooError::internal("the running balance query did not return line ids")
                })?;
                let amount = row.get(1).and_then(Value::as_f64).unwrap_or(0.0);
                let is_anchor = row.get(2).cloned().unwrap_or(Value::Bool(false));
                let balance_start = row.get(3).and_then(Value::as_f64).unwrap_or(0.0);
                let state = row.get(4).cloned().unwrap_or(Value::Null);
                if is_anchor.is_truthy() {
                    current_running_balance = balance_start;
                }
                if state == v!("posted") {
                    current_running_balance += amount;
                }
                if let Some(record) = record_by_id.get(&odoo_orm::identifiers::Id::Db(st_line_id)) {
                    record.set("running_balance", Value::from(current_running_balance)).await?;
                    pending_items = pending_items.difference(record)?;
                }
            }
            // Lines manually deleted from the form view still require to have a value
            // set here, as the field is computed and non-stored.
            for item in pending_items.iter() {
                let running_balance = item.get("running_balance").await?;
                item.set("running_balance", running_balance).await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_internal_index(self)` (account_bank_statement_line.py:267).
    ///
    /// Internal index is a field that holds the combination of the date,
    /// compliment of sequence and id of each line.
    /// Using this prevents us having a compound index, and extensive where clauses.
    /// Without this finding lines before current line (which we need for
    /// calculating the running balance) would need a query like this:
    ///   date < current date OR (date = current date AND sequence > current date) or (
    ///   date = current date AND sequence = current sequence AND id < current id)
    /// which needs to be repeated all over the code.
    /// This would be simply "internal index < current internal index" using this field.
    /// Also, we would need a compound index of date + sequence + id
    /// on the table which is not possible because date is not in this table (it is
    /// in the account move table)
    /// unless we use a sql view which is more complicated.
    pub async fn _compute_internal_index(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // ensure we are using correct value for reversing sequence in the index (2147483647)
        // if for any reason it changes (how unlikely), we need to update this code
        // Python: `assert self._fields['sequence'].column_type[1] == 'int4'`
        let sequence_field = recs.class().get_field("sequence")?;
        if let Some(column_type) = sequence_field.column_type() {
            debug_assert_eq!(column_type.spec, "int4", "the sequence column type changed");
        }

        for st_line in recs
            .filtered(|line| Box::pin(async move { Ok(origin_id_of(line).is_some()) }))
            .await?
            .iter()
        {
            let date = st_line.get("date").await?;
            let date = date
                .as_date()
                .ok_or_else(|| OdooError::internal("statement line without a date"))?;
            let sequence = st_line.get("sequence").await?.to_i64().ok_or_else(|| {
                OdooError::internal("statement line without a sequence")
            })?;
            // Python: `line._origin.id`
            let origin_id = origin_id_of(&st_line)
                .ok_or_else(|| OdooError::internal("statement line without an id"))?;
            let internal_index =
                format!("{}{:0>10}{:0>10}", date.format("%Y%m%d"), MAXINT - sequence, origin_id);
            st_line.set("internal_index", Value::from(internal_index)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_is_reconciled(self)` (account_bank_statement_line.py:295): compute
    /// the field indicating if the statement lines are already reconciled with
    /// something.
    /// This field is used for display purpose (e.g. display the 'cancel' button on
    /// the statement lines).
    /// Also computes the residual amount of the statement line.
    pub async fn _compute_is_reconciled(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for st_line in recs.iter() {
            let (_liquidity_lines, suspense_lines, _other_lines) = seek_for_lines_impl(&st_line).await?;

            // Compute residual amount
            let (transaction_amount_residual, _company_amount_residual) =
                get_statement_line_residual_amounts_impl(&st_line).await?;
            st_line.set("amount_residual", Value::from(transaction_amount_residual)).await?;

            // Compute is_reconciled
            let is_reconciled = if !st_line.id()?.is_truthy() {
                // New record: The journal items are not yet there.
                Value::Bool(false)
            } else if !suspense_lines.is_empty() {
                // In case of the statement line comes from an older version, it could
                // have a residual amount of zero.
                let currencies = suspense_lines.recs("currency_id").await?;
                Value::from(currency_is_zero(&currencies, transaction_amount_residual).await?)
            } else {
                // Python checks `st_line.currency_id.is_zero(st_line.amount)` in the
                // second branch and still sets `True` in both of them; the check is
                // kept for the record.
                let currencies = st_line.recs("currency_id").await?;
                let amount = st_line.get("amount").await?.to_f64().ok_or_else(|| {
                    OdooError::internal("statement line amount is not a float")
                })?;
                let _ = currency_is_zero(&currencies, amount).await?;
                Value::Bool(true)
            };
            st_line.set("is_reconciled", is_reconciled).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_sanitized_account_number(self)` (account_bank_statement_line.py:321).
    pub async fn _compute_sanitized_account_number(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for st_line in recs.iter() {
            let account_number = st_line.get("account_number").await?;
            let sanitized = normalize_account_number(account_number.as_str());
            st_line.set("sanitized_account_number", Value::from(sanitized)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_sql_sanitized_account_number(self, table)` (account_bank_statement_line.py:325):
    /// the SQL term computing `sanitized_account_number` in database
    /// (Python: `compute_sql='_compute_sql_sanitized_account_number'`; the port's
    /// `FieldDef` has no `compute_sql` slot yet — see the status file). Python
    /// accesses `table.account_number` on the `SQL`-like table object, which gives
    /// the qualified column reference; the port takes the table (alias) name as a
    /// string. Python returns a `SQL` object; the dynamic-call form carries its
    /// code (the typed form is [`sql_sanitized_account_number`]).
    pub async fn _compute_sql_sanitized_account_number(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let table: String = p.get("table", String::new())?;
        p.done()?;
        let _ = recs;
        let sql = sql_sanitized_account_number(&table)?;
        Ok(Ret::Value(Value::from(sql.sql_tuple().0)))
    }
}

/// The typed form of `_compute_sql_sanitized_account_number`: the `SQL` term
/// computing the sanitized account number of the given table.
pub(crate) fn sql_sanitized_account_number(table: &str) -> OdooResult<SQL> {
    let column = SQL::identifier_sub(table, "account_number")?;
    SQL::format(r"regexp_replace(upper(%s), '[\W_]+', '', 'g')", [SqlArg::Sql(column)])
}

odoo_orm::method! {
    /// `_search_account_number(self, operator, value)` (account_bank_statement_line.py:328).
    pub async fn _search_account_number(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        let _ = recs;
        let sanitized = if operator == "in" || operator == "not in" {
            let items = value
                .as_slice()
                .map(|items| {
                    items
                        .iter()
                        .map(|item| Value::from(normalize_account_number(item.as_str())))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            Value::from_vec(items)
        } else {
            Value::from(normalize_account_number(value.as_str()))
        };
        let leaf = Value::from_vec(vec![
            Value::from("sanitized_account_number"),
            Value::from(operator.as_str()),
            sanitized,
        ]);
        Ok(Ret::Value(Value::from_vec(vec![leaf])))
    }
}

// ---------------------------------------------------------------------------
// CONSTRAINT METHODS (account_bank_statement_line.py:335-352).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_check_amounts_currencies(self)` (account_bank_statement_line.py:340):
    /// ensure the consistency the specified amounts and the currencies.
    pub async fn _check_amounts_currencies(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for st_line in recs.iter() {
            let foreign_currency = st_line.recs("foreign_currency_id").await?;
            let currency = st_line.recs("currency_id").await?;
            if foreign_currency == currency {
                let name = currency.get("name").await?;
                return Err(OdooError::validation(format!(
                    "The foreign currency must be different than the journal one: {}",
                    name.to_string(),
                )));
            }
            if foreign_currency.is_empty() && st_line.get("amount_currency").await?.is_truthy() {
                return Err(OdooError::validation(
                    "You can't provide an amount in foreign currency without \
                     specifying a foreign currency.",
                ));
            }
            if !st_line.get("amount_currency").await?.is_truthy() && !foreign_currency.is_empty() {
                return Err(OdooError::validation(
                    "You can't provide a foreign currency without specifying an amount in \
                     'Amount in Currency' field.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Tests (the account-number sanitization and the SQL term, no database
// involved).
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use odoo_orm::addon::ModelDef;
    use odoo_orm::environments::Environment;
    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
    use odoo_orm::registry::Registry;

    /// An `account.bank.statement.line` model class carrying this unit's
    /// methods, in a detached environment (no database involved).
    fn st_line_recs() -> Records {
        let mut registry = Registry::init("account_bsl_computes_test", Vec::new());
        let mut class = ModelClass::new(
            "account.bank.statement.line",
            ModelMeta::new("account.bank.statement.line"),
        );
        for method in super::super::AccountBankStatementLine.methods() {
            class.methods.insert(
                method.name.to_string(),
                Arc::new(MethodChain::from_methods(vec![method])),
            );
        }
        registry.set_model("account.bank.statement.line", Arc::new(class));
        let env = Environment::detached(Arc::new(registry));
        env.model("account.bank.statement.line")
    }

    async fn call_value(recs: &Records, method: &str, args: &[Value]) -> Value {
        match recs.call(method, args, &Object::new()).await.unwrap() {
            Ret::Value(value) => value,
            other => panic!("expected a value from {method}, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn test_search_account_number_sanitizes() {
        let recs = st_line_recs();
        let result = call_value(&recs, "_search_account_number", &[v!("="), v!(" BE-001 2518823 03 ")]).await;
        let leaf = result.as_slice().unwrap()[0].clone();
        let leaf = leaf.as_slice().unwrap();
        assert_eq!(leaf[0].as_str(), Some("sanitized_account_number"));
        assert_eq!(leaf[1].as_str(), Some("="));
        assert_eq!(leaf[2].as_str(), Some("BE001251882303"));

        // the `in` operator normalizes every value of the list
        let result = call_value(&recs, "_search_account_number", &[v!("in"), v!(["be-001", "FR76-1"])]).await;
        let leaf = result.as_slice().unwrap()[0].clone();
        let leaf = leaf.as_slice().unwrap();
        assert_eq!(leaf[1].as_str(), Some("in"));
        let values = leaf[2].as_slice().unwrap();
        assert_eq!(values[0].as_str(), Some("BE001"));
        assert_eq!(values[1].as_str(), Some("FR761"));

        // `normalize_account_number(None)` gives the empty string
        let result = call_value(&recs, "_search_account_number", &[v!("like"), Value::Null]).await;
        let leaf = result.as_slice().unwrap()[0].clone();
        assert_eq!(leaf.as_slice().unwrap()[2].as_str(), Some(""));
    }

    #[test]
    fn test_sql_sanitized_account_number() {
        // Python: `SQL(r"regexp_replace(upper(%s), '[\W_]+', '', 'g')",
        //          table.account_number)`
        let sql = sql_sanitized_account_number("st_line").unwrap();
        assert_eq!(
            sql.sql_tuple().0,
            r#"regexp_replace(upper("st_line"."account_number"), '[\W_]+', '', 'g')"#,
        );
        assert!(sql.sql_tuple().1.is_empty());
    }
}
