//! Port of `odoo/addons/account/models/account_partial_reconcile.py`
//! lines 71-100: the constraint method and the compute methods of
//! `account.partial.reconcile` (unit account-mdl-account_partial_reconcile).

use odoo::prelude::*;

use odoo_orm::method::{Params, Ret};

use super::{ids_list_value_of, m2o_id_value, ret_value};

// ---------------------------------------------------------------------------
// CONSTRAINT METHODS (account_partial_reconcile.py:71-79).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_check_required_computed_currencies(self)` (account_partial_reconcile.py:75,
    /// `@api.constrains('debit_currency_id', 'credit_currency_id')`).
    pub async fn _check_required_computed_currencies(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // bad_partials = self.filtered(
        //     lambda partial: not partial.debit_currency_id or not partial.credit_currency_id)
        let bad_partials = recs
            .filtered(|partial| {
                Box::pin(async move {
                    Ok(partial.recs("debit_currency_id").await?.is_empty()
                        || partial.recs("credit_currency_id").await?.is_empty())
                })
            })
            .await?;
        if !bad_partials.is_empty() {
            return Err(OdooError::validation(format!(
                "Missing foreign currencies on partials having ids: {}",
                Value::from_vec(ids_list_value_of(&bad_partials)).to_string(),
            )));
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// COMPUTE METHODS (account_partial_reconcile.py:81-100).
// ---------------------------------------------------------------------------

/// `max(a, b)` on two `date` values (account_partial_reconcile.py:88 and
/// account_partial_reconcile.py:567): Python `max()` compares its arguments; a
/// falsy date (a `False` field value) makes the comparison raise `TypeError`
/// in Python, an internal error in the port.
pub(crate) fn max_date_of(debit_date: Value, credit_date: Value) -> OdooResult<Value> {
    match debit_date.py_cmp(&credit_date) {
        Some(std::cmp::Ordering::Less) => Ok(credit_date),
        Some(_) => Ok(debit_date),
        None => Err(OdooError::internal(format!(
            "'<' not supported between instances of '{}' and '{}' (max date of the matched lines)",
            debit_date.type_name(),
            credit_date.type_name(),
        ))),
    }
}

odoo_orm::method! {
    /// `_compute_max_date(self)` (account_partial_reconcile.py:85,
    /// `@api.depends('debit_move_id.date', 'credit_move_id.date')`).
    pub async fn _compute_max_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for partial in recs.iter() {
            let debit_date = partial.recs("debit_move_id").await?.get("date").await?;
            let credit_date = partial.recs("credit_move_id").await?.get("date").await?;
            partial.set("max_date", max_date_of(debit_date, credit_date)?).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_company_id(self)` (account_partial_reconcile.py:93,
    /// `@api.depends('debit_move_id', 'credit_move_id')`).
    pub async fn _compute_company_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for partial in recs.iter() {
            // Potential exchange diff and caba entries should be created on the
            // invoice side if any
            // Python: `partial.debit_move_id.move_id.is_invoice(True)`
            let debit_move = partial.recs("debit_move_id").await?.recs("move_id").await?;
            let is_invoice = ret_value(
                debit_move.call("is_invoice", &[v!(true)], &Object::new()).await?,
                "account.move.is_invoice",
            )?;
            let company = if is_invoice.is_truthy() {
                partial.recs("debit_move_id").await?.recs("company_id").await?
            } else {
                partial.recs("credit_move_id").await?.recs("company_id").await?
            };
            partial.set("company_id", m2o_id_value(&company)).await?;
        }
        Ok(Ret::None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use chrono::NaiveDate;

    /// `max()` of the two move-line dates (account_partial_reconcile.py:88).
    #[test]
    fn test_max_date_of_takes_the_later_date() {
        let earlier = Value::from(NaiveDate::from_ymd_opt(2024, 1, 14).unwrap());
        let later = Value::from(NaiveDate::from_ymd_opt(2024, 1, 15).unwrap());
        assert_eq!(max_date_of(earlier.clone(), later.clone()).unwrap(), later);
        assert_eq!(max_date_of(later.clone(), earlier.clone()).unwrap(), later);
        // Python `max(a, b)` returns `a` when both are equal
        assert_eq!(max_date_of(earlier.clone(), earlier.clone()).unwrap(), earlier);
        // two falsy dates compare like bools in Python (`max(False, False)` is
        // `False`, no TypeError)
        assert_eq!(max_date_of(Value::Bool(false), Value::Bool(false)).unwrap(), Value::Bool(false));
    }

    /// A falsy date against a real one makes Python's `max()` raise
    /// `TypeError`; the port an internal error.
    #[test]
    fn test_max_date_of_rejects_falsy_dates() {
        let date = Value::from(NaiveDate::from_ymd_opt(2024, 1, 14).unwrap());
        let err = max_date_of(Value::Bool(false), date.clone()).unwrap_err();
        assert!(!err.is_user_error());
        assert!(format!("{err}").contains("not supported between instances"));
        let err = max_date_of(date, Value::Bool(false)).unwrap_err();
        assert!(format!("{err}").contains("not supported between instances"));
    }
}
