//! The recurring-entry methods of `account.move`
//! (`odoo/addons/account/models/account_move.py` lines 4969-5035): the
//! period delta, the copy of a periodic entry and the fields to copy.

use chrono::{Datelike, NaiveDate};

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_tools::date_utils::{add, RelativeDelta};
use odoo_tools::sql::SqlArg;

use super::call_value;

method! {
    /// `_apply_delta_recurring_entries(self, date, date_origin, period)` —
    /// `@api.model` (account_move.py:4974): advances date by `period` months,
    /// maintaining original day of the month if possible.
    pub async fn _apply_delta_recurring_entries(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let date_value: Value = p.get("date", Value::Bool(false))?;
        let date_origin_value: Value = p.get("date_origin", Value::Bool(false))?;
        let period: String = p.get("period", "no".to_string())?;
        p.done()?;
        let date: NaiveDate = date_value
            .as_date()
            .ok_or_else(|| OdooError::internal("date must be a date"))?;
        let date_origin: NaiveDate = date_origin_value
            .as_date()
            .ok_or_else(|| OdooError::internal("date_origin must be a date"))?;
        // deltas = {'monthly': 1, 'quarterly': 3, 'yearly': 12}
        let delta = match period.as_str() {
            "monthly" => 1,
            "quarterly" => 3,
            "yearly" => 12,
            _ => return Err(OdooError::internal(format!("KeyError: '{period}' is not in the period deltas"))),
        };
        let prev_months = (date.year() - date_origin.year()) as i64 * 12 + date.month() as i64 - date_origin.month() as i64;
        let next = add(date_origin, RelativeDelta::months(delta + prev_months))?;
        Ok(Ret::Value(Value::from(next)))
    }
}

method! {
    /// `_copy_recurring_entries(self)` (account_move.py:4980): creates a copy
    /// of a recurring (periodic) entry and adjusts its dates for the next
    /// period. Meant to be called right after posting a periodic entry.
    /// Copies extra fields as defined by `_get_fields_to_copy_recurring_entries()`.
    pub async fn _copy_recurring_entries(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut moves_next_dates: Vec<(Records, NaiveDate)> = Vec::new();
        for record in recs.iter() {
            // record.auto_post_origin_id = record.auto_post_origin_id or record
            // (the original entry references itself)
            let origin = record.recs("auto_post_origin_id").await?;
            let origin = if origin.is_empty() {
                let own_id = record.id()?;
                record.set("auto_post_origin_id", own_id.to_value()).await?;
                record.recs("auto_post_origin_id").await?
            } else {
                origin
            };
            let next_date = call_value(
                recs
                    .call(
                        "_apply_delta_recurring_entries",
                        &[
                            record.get("date").await?,
                            origin.get("date").await?,
                            record.get("auto_post").await?,
                        ],
                        &Object::new(),
                    )
                    .await?,
            );
            let next_date = next_date
                .as_date()
                .ok_or_else(|| OdooError::internal("the next recurring date must be a date"))?;
            // if not record.auto_post_until or next_date <= record.auto_post_until
            let auto_post_until = record.get("auto_post_until").await?;
            let continues = match auto_post_until.as_date() {
                Some(until) => next_date <= until,
                None => !auto_post_until.is_truthy(),
            };
            if continues {
                moves_next_dates.push((record, next_date));
            }
        }
        if moves_next_dates.is_empty() {
            return Ok(Ret::None);
        }
        recs.flush_model(Some(&["date", "auto_post_origin_id"])).await?;
        // values = SQL(', ').join(SQL('(%s::int4, %s::int4, %s::date)', ...))
        let mut value_terms = Vec::with_capacity(moves_next_dates.len());
        for (move_, next_date) in &moves_next_dates {
            let origin = move_.recs("auto_post_origin_id").await?;
            value_terms.push(odoo_tools::sql::SQL::format(
                "(%s::int4, %s::int4, %s::date)",
                [
                    move_.get("id").await?.to_id().unwrap_or_default().into(),
                    origin.get("id").await?.to_id().unwrap_or_default().into(),
                    Value::from(*next_date).into(),
                ],
            )?);
        }
        let values = odoo_tools::sql::SQL::new(", ")?.join(value_terms.into_iter().map(SqlArg::Sql))?;
        // The Python query passes the values as the named argument
        // `%(values)s`; converted to its positional form.
        let sql = odoo_tools::sql::SQL::format(
            r#"
               SELECT current_move.id,
                      EXISTS (
                          SELECT 1
                            FROM account_move AS next_move
                           WHERE next_move.auto_post_origin_id = current_move.auto_post_origin_id
                             AND next_move.date = current_move.next_date
                      )
                 FROM (VALUES %s) AS current_move(id, auto_post_origin_id, next_date)
            "#,
            [values.into()],
        )?;
        let rows = recs.env().execute_query(&sql).await?;
        // recurrence_exists = dict(execute_query(...)): move id -> truthy flag
        let mut recurrence_exists: Vec<(i64, Value)> = Vec::with_capacity(rows.len());
        for row in rows {
            if let (Some(id), Some(exists)) = (row.first().and_then(Value::as_i64), row.get(1)) {
                recurrence_exists.push((id, exists.clone()));
            }
        }
        for (record, next_date) in moves_next_dates {
            let record_id = record
                .id()?
                .as_i64()
                .ok_or_else(|| OdooError::internal("cannot copy a not-yet-saved move"))?;
            // if not recurrence_exists.get(record.id)
            let exists = recurrence_exists
                .iter()
                .find(|(id, _)| *id == record_id)
                .map(|(_, flag)| flag.clone())
                .unwrap_or(Value::Bool(false));
            if !exists.is_truthy() {
                let default = call_value(
                    record
                        .call(
                            "_get_fields_to_copy_recurring_entries",
                            &[v!({"date": Value::from(next_date)})],
                            &Object::new(),
                        )
                        .await?,
                );
                let default = default
                    .as_object()
                    .cloned()
                    .ok_or_else(|| OdooError::internal("_get_fields_to_copy_recurring_entries() must return a dict"))?;
                record.copy(Some(default)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_fields_to_copy_recurring_entries(self, values)`
    /// (account_move.py:5018): determines which extra fields to copy when
    /// copying a recurring entry. To be extended by modules that add fields
    /// with copy=False (implicit or explicit) whenever the opposite behavior
    /// is expected for recurring invoices.
    pub async fn _get_fields_to_copy_recurring_entries(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let values_value: Value = p.get("values", Value::Bool(false))?;
        p.done()?;
        let mut values = values_value
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("values must be a dict"))?;
        // Python mutates and returns the same dict the caller passed; the
        // port works on the copy carried by the `Value`.
        values.insert("auto_post".to_string(), recs.get("auto_post").await?);
        values.insert("auto_post_until".to_string(), recs.get("auto_post_until").await?);
        values.insert(
            "auto_post_origin_id".to_string(),
            recs.recs("auto_post_origin_id").await?.get("id").await?,
        );
        values.insert(
            "invoice_user_id".to_string(),
            recs.recs("invoice_user_id").await?.get("id").await?,
        );
        values.insert("review_state".to_string(), recs.get("review_state").await?);
        let invoice_date = recs.get("invoice_date").await?;
        if invoice_date.is_truthy() {
            let next_invoice_date = call_value(
                recs
                    .call(
                        "_apply_delta_recurring_entries",
                        &[
                            invoice_date,
                            recs.recs("auto_post_origin_id").await?.get("invoice_date").await?,
                            recs.get("auto_post").await?,
                        ],
                        &Object::new(),
                    )
                    .await?,
            );
            values.insert("invoice_date".to_string(), next_invoice_date);
        }
        let payment_term = recs.recs("invoice_payment_term_id").await?;
        let invoice_date_due = recs.get("invoice_date_due").await?;
        if payment_term.is_empty() && invoice_date_due.is_truthy() {
            // no payment terms: maintain timedelta between due date and accounting date
            let date = values.get("date").cloned().unwrap_or(Value::Bool(false));
            let date = date
                .as_date()
                .ok_or_else(|| OdooError::internal("values['date'] must be a date"))?;
            let due = invoice_date_due
                .as_date()
                .ok_or_else(|| OdooError::internal("invoice_date_due must be a date"))?;
            let move_date = recs
                .get("date")
                .await?
                .as_date()
                .ok_or_else(|| OdooError::internal("date must be a date"))?;
            let next_due = date + (due - move_date);
            values.insert("invoice_date_due".to_string(), Value::from(next_due));
        }
        Ok(Ret::Value(Value::Object(values)))
    }
}
