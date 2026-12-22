//! The accounting-date and lock-date helpers of `AccountMove`
//! (`odoo/addons/account/models/account_move.py` lines 7578-7657) and the
//! preview values of the move form.

use chrono::{Datelike, NaiveDate, TimeDelta};

use odoo::prelude::*;
use odoo_orm::fields_temporal::date_context_today;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_tools::date_utils;

use super::helpers::{
    call_value, format_date_env, format_lang_env, ids_of_value, ids_value, is_sale_document,
    recs_of_value,
};

method! {
    /// `_get_accounting_date(self, invoice_date, has_tax, lock_dates=None)`
    /// (account_move.py:7578): get correct accounting date for previous
    /// periods, taking tax lock date and affected journal into account.
    ///
    /// When registering an invoice in the past, we still want the sequence to
    /// be increasing. We then take the last day of the period, depending on
    /// the sequence format.
    ///
    /// If there is a tax lock date and there are taxes involved, we register
    /// the invoice at the last date of the first open period.
    ///
    /// :param invoice_date (datetime.date): The invoice date
    /// :param has_tax (bool): Iff any taxes are involved in the lines of the invoice
    /// :param lock_dates: Like result from `_get_violated_lock_dates`;
    ///                    Can be used to avoid recomputing them in case they are already known.
    /// :rtype: datetime.date
    pub async fn _get_accounting_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let invoice_date: Option<NaiveDate> = p.opt("invoice_date")?;
        let has_tax: Option<bool> = p.opt("has_tax")?;
        let lock_dates_value = p.get("lock_dates", Value::Null)?;
        p.done()?;
        let invoice_date = invoice_date.ok_or_else(|| {
            OdooError::internal("_get_accounting_date() missing required argument: 'invoice_date'")
        })?;
        let has_tax = has_tax.ok_or_else(|| {
            OdooError::internal("_get_accounting_date() missing required argument: 'has_tax'")
        })?;
        recs.ensure_one()?;

        // lock_dates = lock_dates or self._get_violated_lock_dates(invoice_date, has_tax)
        let lock_dates = if lock_dates_value.is_truthy() {
            lock_dates_value
        } else {
            call_value(
                recs
                    .call(
                        "_get_violated_lock_dates",
                        &[Value::from(invoice_date), Value::from(has_tax)],
                        &Object::new(),
                    )
                    .await?,
            )
        };
        let today = date_context_today(recs, None).await?;
        // highest_name = self.highest_name or self._get_last_sequence(relaxed=True)
        let mut highest_name = recs.get("highest_name").await?;
        if !highest_name.is_truthy() {
            highest_name = call_value(
                recs.call("_get_last_sequence", &[], &vals! {"relaxed": true}).await?,
            );
        }
        let number_reset = call_value(
            recs
                .call("_deduce_sequence_number_reset", &[highest_name.clone()], &Object::new())
                .await?,
        );
        let mut invoice_date = invoice_date;
        let lock_dates_list = lock_dates.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
        if !lock_dates_list.is_empty() {
            // invoice_date = lock_dates[-1][0] + timedelta(days=1)
            let last = lock_dates_list
                .last()
                .ok_or_else(|| OdooError::internal("IndexError: list index out of range"))?
                .as_slice()
                .and_then(|tuple| tuple.first())
                .and_then(Value::as_date)
                .ok_or_else(|| {
                    OdooError::internal("the lock dates must be (date, message) tuples")
                })?;
            let one_day = TimeDelta::try_days(1)
                .ok_or_else(|| OdooError::internal("invalid timedelta of one day"))?;
            invoice_date = last
                .checked_add_signed(one_day)
                .ok_or_else(|| OdooError::internal("date overflow adding one day"))?;
        }
        if is_sale_document(recs, true).await? {
            if !lock_dates_list.is_empty() {
                if !highest_name.is_truthy() || number_reset.py_eq(&v!("month")) {
                    let (_, end_of_month) = date_utils::get_month(invoice_date)?;
                    return Ok(Ret::Value(Value::from(today.min(end_of_month))));
                } else if number_reset.py_eq(&v!("year")) {
                    let end_of_year = date_utils::end_of(invoice_date, "year")?;
                    return Ok(Ret::Value(Value::from(today.min(end_of_year))));
                }
            }
        } else {
            if !highest_name.is_truthy()
                || number_reset.py_eq(&v!("month"))
                || number_reset.py_eq(&v!("year_range_month"))
            {
                if (today.year(), today.month()) > (invoice_date.year(), invoice_date.month()) {
                    let (_, end_of_month) = date_utils::get_month(invoice_date)?;
                    return Ok(Ret::Value(Value::from(end_of_month)));
                } else {
                    return Ok(Ret::Value(Value::from(invoice_date.max(today))));
                }
            } else if number_reset.py_eq(&v!("year")) {
                if today.year() > invoice_date.year() {
                    // date(invoice_date.year, 12, 31)
                    let december_31 = NaiveDate::from_ymd_opt(invoice_date.year(), 12, 31)
                        .ok_or_else(|| OdooError::internal("invalid December 31 date"))?;
                    return Ok(Ret::Value(Value::from(december_31)));
                } else {
                    return Ok(Ret::Value(Value::from(invoice_date.max(today))));
                }
            }
        }
        Ok(Ret::Value(Value::from(invoice_date)))
    }
}

method! {
    /// `_get_violated_lock_dates(self, invoice_date, has_tax)`
    /// (account_move.py:7617): get all the lock dates affecting the current
    /// invoice_date.
    ///
    /// :param invoice_date: The invoice date
    /// :param has_tax: If any taxes are involved in the lines of the invoice
    /// :return: a list of tuples containing the lock dates affecting this move, ordered chronologically.
    pub async fn _get_violated_lock_dates(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let invoice_date: Option<NaiveDate> = p.opt("invoice_date")?;
        let has_tax: Option<bool> = p.opt("has_tax")?;
        p.done()?;
        let invoice_date = invoice_date.ok_or_else(|| {
            OdooError::internal("_get_violated_lock_dates() missing required argument: 'invoice_date'")
        })?;
        let has_tax = has_tax.ok_or_else(|| {
            OdooError::internal("_get_violated_lock_dates() missing required argument: 'has_tax'")
        })?;
        recs.ensure_one()?;
        Ok(Ret::Value(call_value(
            recs
                .recs("company_id")
                .await?
                .call(
                    "_get_violated_lock_dates",
                    &[
                        Value::from(invoice_date),
                        Value::from(has_tax),
                        ids_value(&recs.recs("journal_id").await?),
                    ],
                    &Object::new(),
                )
                .await?,
        )))
    }
}

method! {
    /// `_get_lock_date_message(self, invoice_date, has_tax)`
    /// (account_move.py:7626): get a message describing the latest lock date
    /// affecting the specified date.
    ///
    /// :param invoice_date: The date to be checked
    /// :param has_tax: If any taxes are involved in the lines of the invoice
    /// :return: a message describing the latest lock date affecting this move and the date it will be
    ///          accounted on if posted, or False if no lock dates affect this move.
    pub async fn _get_lock_date_message(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let invoice_date: Option<NaiveDate> = p.opt("invoice_date")?;
        let has_tax: Option<bool> = p.opt("has_tax")?;
        p.done()?;
        let invoice_date = invoice_date.ok_or_else(|| {
            OdooError::internal("_get_lock_date_message() missing required argument: 'invoice_date'")
        })?;
        let has_tax = has_tax.ok_or_else(|| {
            OdooError::internal("_get_lock_date_message() missing required argument: 'has_tax'")
        })?;
        let lock_dates = call_value(
            recs
                .call(
                    "_get_violated_lock_dates",
                    &[Value::from(invoice_date), Value::from(has_tax)],
                    &Object::new(),
                )
                .await?,
        );
        if lock_dates.is_truthy() {
            let invoice_date = call_value(
                recs
                    .call(
                        "_get_accounting_date",
                        &[Value::from(invoice_date), Value::from(has_tax)],
                        &vals! {"lock_dates": lock_dates.clone()},
                    )
                    .await?,
            );
            // The date is being set prior to: %(lock_date_info)s. The Journal
            // Entry will be accounted on %(invoice_date)s upon posting.
            let lock_date_info = call_value(
                recs
                    .model("res.company")
                    .call("_format_lock_dates", &[lock_dates], &Object::new())
                    .await?,
            )
            .to_string();
            let formatted_date = format_date_env(recs, &invoice_date).await?;
            return Ok(Ret::Value(Value::from(format!(
                "The date is being set prior to: {lock_date_info}. The Journal Entry will be \
                 accounted on {formatted_date} upon posting."
            ))));
        }
        Ok(Ret::Value(Value::Bool(false)))
    }
}

method! {
    /// `_move_dict_to_preview_vals(self, move_vals, currency_id=None)` —
    /// `@api.model` (account_move.py:7644). The `currency_id` recordset
    /// travels as its ids (contract §14).
    pub async fn _move_dict_to_preview_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let move_vals_value = p.get("move_vals", Value::Null)?;
        let currency_id_value = p.opt::<Value>("currency_id")?;
        p.done()?;
        let move_vals = move_vals_value.as_object().ok_or_else(|| {
            OdooError::internal("move_vals must be a dict of values")
        })?;
        let currency_id = currency_id_value
            .map(|value| recs_of_value(&value, &recs.model("res.currency")))
            .unwrap_or_else(|| recs.model("res.currency").browse(()));

        let date = move_vals.get("date").ok_or_else(|| OdooError::internal("KeyError: 'date'"))?;
        let ref_value = move_vals.get("ref").ok_or_else(|| OdooError::internal("KeyError: 'ref'"))?;
        let line_ids = move_vals
            .get("line_ids")
            .ok_or_else(|| OdooError::internal("KeyError: 'line_ids'"))?
            .as_slice()
            .map(<[Value]>::to_vec)
            .ok_or_else(|| OdooError::internal("KeyError: 'line_ids'"))?;

        // 'group_name': "%s, %s" % (format_date(...) or _('[Not set]'), move_vals['ref'])
        let formatted_date = format_date_env(recs, date).await?;
        let group_date = if formatted_date.is_empty() {
            "[Not set]".to_string()
        } else {
            formatted_date
        };
        let group_name = format!("{}, {}", group_date, ref_value.to_string());

        // the formatLang(and/or) of one line: `currency_id and formatLang(...) or
        // line[2]['debit']` — the formatted amount when a currency is given,
        // the raw value otherwise (a falsy formatted amount falls back too).
        async fn format_or_raw(
            recs: &Records,
            value: &Value,
            currency_id: &Records,
        ) -> OdooResult<Value> {
            let raw = value.clone();
            if !currency_id.is_empty() {
                let amount = value.to_f64().ok_or_else(|| {
                    OdooError::internal("the line debit/credit must be a number")
                })?;
                let formatted = format_lang_env(recs, amount, Some(currency_id)).await?;
                if !formatted.is_empty() {
                    return Ok(Value::from(formatted));
                }
            }
            Ok(raw)
        }

        let mut items_vals: Vec<Value> = Vec::with_capacity(line_ids.len());
        for line in &line_ids {
            let parts = line
                .as_slice()
                .ok_or_else(|| OdooError::internal("the line_ids commands must be triples"))?;
            if parts.len() < 3 {
                return Err(OdooError::internal("the line_ids commands must be triples"));
            }
            let Value::Object(line_vals) = &parts[2] else {
                return Err(OdooError::internal("the line_ids command values must be a dict"));
            };
            let mut line_vals = line_vals.clone();
            if let Some(partner_id) = line_vals.get("partner_id") {
                // sudo is needed to compute display_name in a multi companies environment
                let display_name = recs
                    .model("res.partner")
                    .browse(ids_of_value(partner_id))
                    .sudo(true)
                    .get("display_name")
                    .await?;
                line_vals.insert("partner_id".to_string(), display_name);
            }
            let account_display_name = recs
                .model("account.account")
                .browse(ids_of_value(
                    line_vals
                        .get("account_id")
                        .ok_or_else(|| OdooError::internal("KeyError: 'account_id'"))?,
                ))
                .get("display_name")
                .await?;
            line_vals.insert(
                "account_id".to_string(),
                if account_display_name.is_truthy() {
                    account_display_name
                } else {
                    v!("Destination Account")
                },
            );
            let debit = line_vals.get("debit").ok_or_else(|| OdooError::internal("KeyError: 'debit'"))?;
            line_vals.insert("debit".to_string(), format_or_raw(recs, debit, &currency_id).await?);
            let credit = line_vals.get("credit").ok_or_else(|| OdooError::internal("KeyError: 'credit'"))?;
            line_vals.insert("credit".to_string(), format_or_raw(recs, credit, &currency_id).await?);

            // rebuild the command triple with the same container shape
            let mut new_parts: Vec<Value> = parts.to_vec();
            new_parts[2] = Value::Object(line_vals);
            items_vals.push(if matches!(line, Value::Tuple(_)) {
                Value::Tuple(new_parts)
            } else {
                Value::Array(new_parts)
            });
        }

        let mut preview_vals = Object::new();
        preview_vals.insert("group_name".to_string(), Value::from(group_name));
        preview_vals.insert("items_vals".to_string(), Value::from_vec(items_vals));
        Ok(Ret::Value(Value::Object(preview_vals)))
    }
}
