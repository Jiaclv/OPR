//! Port of `odoo/addons/account/models/company.py`: the lock-date machinery of
//! `ResCompany` — the statement-line redirect helpers, `_validate_locks`, the
//! user lock dates and their violation checks (lines 671-894)
//! (unit account-mdl-company_2).

use odoo::prelude::*;

use odoo_orm::fields_temporal;
use odoo_orm::method::{Params, Ret};
use odoo_orm::prelude::*;

use super::util::{date_min, format_date_value, ids_value_list, rec_ids_value, recs_of_value, ret_value};
use super::LOCK_DATE_FIELDS;

// ---------------------------------------------------------------------------
// The statement-line redirect helpers (company.py:671-703).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_get_unreconciled_statement_lines_redirect_action(self,
    /// unreconciled_statement_lines)` (company.py:671): the action redirecting
    /// to the statement lines that are not already reconciled. It can i.e. be
    /// used when setting a fiscal year lock date or hashing all entries until
    /// a certain date.
    ///
    /// :param unreconciled_statement_lines: The statement lines (ids through a
    ///   dynamic call, contract §13).
    /// :return: A dictionary representing a window action.
    pub async fn _get_unreconciled_statement_lines_redirect_action(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let unreconciled_value: Value = p.get("unreconciled_statement_lines", Value::Bool(false))?;
        p.done()?;
        let unreconciled_statement_lines = recs_of_value(&unreconciled_value, recs, "account.bank.statement.line");
        let mut action = Object::new();
        action.insert("name".to_string(), v!("Unreconciled Transactions"));
        action.insert("type".to_string(), v!("ir.actions.act_window"));
        action.insert("res_model".to_string(), v!("account.bank.statement.line"));
        action.insert("context".to_string(), v!({"create": false}));
        if unreconciled_statement_lines.len() == 1 {
            action.insert("view_mode".to_string(), v!("form"));
            action.insert("res_id".to_string(), unreconciled_statement_lines.id()?.to_value());
        } else {
            action.insert("view_mode".to_string(), v!("list,form"));
            action.insert("domain".to_string(), v!(["id", "in", ids_value_list(&unreconciled_statement_lines)?]));
        }
        Ok(Ret::Value(Value::Object(action)))
    }
}

odoo_orm::method! {
    /// `_get_unreconciled_statement_lines_domain(self, last_date)` (company.py:697).
    pub async fn _get_unreconciled_statement_lines_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let last_date: Value = p.get("last_date", Value::Bool(false))?;
        p.done()?;
        Ok(Ret::Value(v!([
            v!(["company_id", "child_of", Value::from_vec(ids_value_list(recs)?)]),
            v!(["is_reconciled", "=", false]),
            v!(["date", "<=", last_date]),
            v!(["move_id.state", "in", v!(["draft", "posted"])]),
        ])))
    }
}

// ---------------------------------------------------------------------------
// `_validate_locks` (company.py:705).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_validate_locks(self, values)` (company.py:705): check that the lock
    /// date changes are valid.
    /// * Check that we do not decrease or remove the hard lock dates.
    /// * Check there are no unreconciled bank statement lines in the period we want to lock.
    /// * Check there are no unhashed journal entires in the period we want to lock.
    /// :param vals: The values passed to the write method.
    pub async fn _validate_locks(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let values: Value = p.get("values", Value::Bool(false))?;
        p.done()?;
        // new_locks = {field: fields.Date.to_date(values[field]) for field in LOCK_DATE_FIELDS if field in values}
        let mut new_locks: Vec<(&str, chrono::NaiveDate)> = Vec::new();
        for field in LOCK_DATE_FIELDS {
            if let Some(value) = values.get(field) {
                if let Some(date) = fields_temporal::date_to_date(value)? {
                    new_locks.push((field, date));
                } else {
                    // Python: `fields.Date.to_date(False)` is `False`; a falsy
                    // value carries no lock date
                }
            }
        }
        let lock_of = |name: &str| new_locks.iter().find(|(field, _)| *field == name).map(|(_, date)| *date);
        let fiscalyear_lock_date = lock_of("fiscalyear_lock_date");
        let hard_lock_date = lock_of("hard_lock_date");
        let fiscal_lock_date = if fiscalyear_lock_date.is_some() || hard_lock_date.is_some() {
            Some(fiscalyear_lock_date.unwrap_or_else(date_min).max(hard_lock_date.unwrap_or_else(date_min)))
        } else {
            None
        };

        if lock_of("hard_lock_date").is_some() {
            for company in recs.iter() {
                let current = company.get("hard_lock_date").await?;
                if !current.is_truthy() {
                    continue;
                }
                let Some(hard) = hard_lock_date else {
                    return Err(OdooError::user("The Hard Lock Date cannot be removed."));
                };
                let current = current.as_date().ok_or_else(|| OdooError::internal("hard_lock_date is not a date"))?;
                if hard < current {
                    return Err(OdooError::user("A new Hard Lock Date must be posterior (or equal) to the previous one."));
                }
            }
        }

        if let Some(hard_lock_date) = hard_lock_date {
            let draft_entries = recs
                .model("account.move")
                .search(
                    &v!([
                        v!(["company_id", "child_of", Value::from_vec(ids_value_list(recs)?)]),
                        v!(["state", "=", "draft"]),
                        v!(["date", "<=", Value::Date(hard_lock_date)]),
                    ]),
                    0,
                    None,
                    None,
                )
                .await?;
            if !draft_entries.is_empty() {
                let error_msg = "There are still draft entries in the period you want to hard lock. You should either post or delete them.";
                let search_view = recs.env().ref_("account.view_account_move_filter", true).await?;
                let list_view = recs.env().ref_("account.view_move_tree_multi_edit", true).await?;
                let form_view = recs.env().ref_("account.view_move_form", true).await?;
                let action_error = v!({
                    "view_mode": "list",
                    "name": "Draft Entries",
                    "res_model": "account.move",
                    "type": "ir.actions.act_window",
                    "domain": v!(["id", "in", Value::from_vec(ids_value_list(&draft_entries)?)]),
                    "search_view_id": v!([view_id(&search_view)?, v!("search")]),
                    "views": v!([v!([view_id(&list_view)?, v!("list")]), v!([view_id(&form_view)?, v!("form")])]),
                });
                return Err(OdooError::RedirectWarning {
                    message: error_msg.to_string(),
                    action: action_error,
                    button_text: "Show draft entries".to_string(),
                    additional_context: Value::Null,
                });
            }
        }

        // Check for unreconciled bank statement lines
        if let Some(fiscal_lock_date) = fiscal_lock_date {
            let domain = ret_value(
                recs.call("_get_unreconciled_statement_lines_domain", &[Value::Date(fiscal_lock_date)], &Object::new()).await?,
                "_get_unreconciled_statement_lines_domain",
            )?;
            let unreconciled_statement_lines = recs.model("account.bank.statement.line").search(&domain, 0, None, None).await?;
            if !unreconciled_statement_lines.is_empty() {
                let error_msg = recs
                    .env()
                    .translate(
                        "There are still unreconciled bank transactions in the period you want to lock. \
                         You should either reconcile or delete them.",
                    )
                    .await?;
                let action_value = ret_value(
                    recs.call(
                        "_get_unreconciled_statement_lines_redirect_action",
                        &[rec_ids_value(&unreconciled_statement_lines)?],
                        &Object::new(),
                    )
                    .await?,
                    "_get_unreconciled_statement_lines_redirect_action",
                )?;
                let button_text = recs.env().translate("Show Unreconciled Bank Transactions").await?;
                return Err(OdooError::RedirectWarning {
                    message: error_msg,
                    action: action_value,
                    button_text,
                    additional_context: Value::Null,
                });
            }
        }
        Ok(Ret::None)
    }
}

/// `.id` of an optional `env.ref` record (`None` reads as `False`, like a
/// missing `id`).
fn view_id(view: &Option<Records>) -> OdooResult<Value> {
    match view {
        Some(view) if !view.is_empty() => Ok(view.id()?.to_value()),
        _ => Ok(Value::Bool(false)),
    }
}

// ---------------------------------------------------------------------------
// The user lock dates (company.py:762-828).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_get_user_lock_date(self, soft_lock_date_field, ignore_exceptions=False)`
    /// (company.py:762): get the lock date called `soft_lock_date_field` for
    /// this company depending on the user. We consider the field and
    /// exceptions (except if `ignore_exceptions`) for it in this company and
    /// the parent companies.
    /// :param str soft_lock_date_field: One of the lock date fields (except 'hard_lock_date'; see SOFT_LOCK_DATE_FIELDS)
    /// :param bool ignore_exceptions: Whether we ignore exceptions or not
    /// :return the user lock date
    pub async fn _get_user_lock_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let soft_lock_date_field: String = p.get("soft_lock_date_field", String::new())?;
        let ignore_exceptions: bool = p.get("ignore_exceptions", false)?;
        p.done()?;
        recs.ensure_one()?;
        let mut soft_lock_date = date_min();
        // We need to use sudo, since we might not have access to a parent company.
        let parents = recs.sudo(true).recs("parent_ids").await?;
        for company in parents.iter() {
            let company_lock = company.get(&soft_lock_date_field).await?;
            if company_lock.is_truthy() {
                let exception_date = if ignore_exceptions {
                    None
                } else {
                    let domain = v!([
                        v!(["state", "=", "active"]),
                        v!("|"),
                        v!(["user_id", "=", Value::Null]),
                        v!(["user_id", "=", recs.env().uid()]),
                        v!([Value::from(soft_lock_date_field.as_str()), "<", company_lock.clone()]),
                        v!(["company_id", "=", company.id()?.to_value()]),
                    ]);
                    let exception = recs
                        .model("account.lock_exception")
                        .search(&domain, 0, Some(1), Some("lock_date asc NULLS FIRST"))
                        .await?;
                    if exception.is_empty() {
                        None
                    } else {
                        let value = exception.get(&soft_lock_date_field).await?;
                        value.as_date()
                    }
                };
                match exception_date {
                    // The search domain of the exception ensures
                    // `exception[soft_lock_date_field] < company[soft_lock_date_field]`
                    // or `exception[soft_lock_date_field] is False`
                    Some(date) => soft_lock_date = soft_lock_date.max(date),
                    None => {
                        if let Some(date) = company_lock.as_date() {
                            soft_lock_date = soft_lock_date.max(date);
                        }
                    }
                }
            }
        }
        Ok(Ret::Value(Value::Date(soft_lock_date)))
    }
}

odoo_orm::method! {
    /// `_get_user_fiscal_lock_date(self, journal, ignore_exceptions=False)`
    /// (company.py:797): get the fiscal lock date for this company (depending
    /// on the affected journal) accounting for potential user exceptions.
    /// :param bool ignore_exceptions: Whether we ignore exceptions or not
    /// :return the lock date
    pub async fn _get_user_fiscal_lock_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let journal_value: Value = p.get("journal", Value::Bool(false))?;
        let ignore_exceptions: bool = p.get("ignore_exceptions", false)?;
        p.done()?;
        recs.ensure_one()?;
        let company = recs.with_context(vals! {"ignore_exceptions": ignore_exceptions});
        let fiscalyear = company.get("user_fiscalyear_lock_date").await?.as_date().unwrap_or_else(date_min);
        let hard = company.get("user_hard_lock_date").await?.as_date().unwrap_or_else(date_min);
        let mut lock = fiscalyear.max(hard);
        let journal = recs_of_value(&journal_value, recs, "account.journal");
        if !journal.is_empty() {
            let journal_type = journal.get("type").await?;
            if journal_type == v!("sale") {
                let sale = company.get("user_sale_lock_date").await?.as_date().unwrap_or_else(date_min);
                lock = sale.max(lock);
            } else if journal_type == v!("purchase") {
                let purchase = company.get("user_purchase_lock_date").await?.as_date().unwrap_or_else(date_min);
                lock = purchase.max(lock);
            }
        }
        Ok(Ret::Value(Value::Date(lock)))
    }
}

odoo_orm::method! {
    /// `_get_violated_soft_lock_date(self, soft_lock_date_field, date)`
    /// (company.py:811): check whether `date` violates the lock date called
    /// `soft_lock_date_field`.
    /// :param str soft_lock_date_field: One of the lock date fields (except 'hard_lock_date'; see SOFT_LOCK_DATE_FIELDS)
    /// :param date: We check whether this date is prior or equal to the lock date.
    /// :return the violated lock date as a date (or `None`)
    pub async fn _get_violated_soft_lock_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let soft_lock_date_field: String = p.get("soft_lock_date_field", String::new())?;
        let date_value: Value = p.get("date", Value::Bool(false))?;
        p.done()?;
        let mut violated_date: Option<chrono::NaiveDate> = None;
        if !recs.is_empty() {
            recs.ensure_one()?;
            let user_lock_date_field = format!("user_{soft_lock_date_field}");
            let accounting_date = date_value.as_date().ok_or_else(|| OdooError::internal("date is not a date"))?;
            let regular_lock_date = recs
                .with_context(vals! {"ignore_exceptions": true})
                .get(&user_lock_date_field)
                .await?
                .as_date()
                .unwrap_or_else(date_min);
            if accounting_date <= regular_lock_date {
                let user_lock_date = recs
                    .with_context(vals! {"ignore_exceptions": false})
                    .get(&user_lock_date_field)
                    .await?
                    .as_date()
                    .unwrap_or_else(date_min);
                violated_date = if accounting_date > user_lock_date { None } else { Some(user_lock_date) };
            }
        }
        Ok(Ret::Value(match violated_date {
            Some(date) => Value::Date(date),
            None => Value::Bool(false),
        }))
    }
}

// ---------------------------------------------------------------------------
// The violation lists (company.py:830-894).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_get_lock_date_violations(self, accounting_date, fiscalyear=True,
    /// sale=True, purchase=True, tax=True, hard=True)` (company.py:830): get
    /// all the lock dates affecting the current accounting_date.
    /// :param accounting_date:      The accounting date
    /// :param bool fiscalyear:      Whether we should check the `fiscalyear_lock_date`
    /// :param bool sale:            Whether we should check the `sale_lock_date`
    /// :param bool purchase:        Whether we should check the `purchase_lock_date`
    /// :param bool tax:             Whether we should check the `tax_lock_date`
    /// :param bool hard:            Whether we should check the `hard_lock_date`
    /// :return: a list of tuples containing the lock dates (not ordered chronologically).
    pub async fn _get_lock_date_violations(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let accounting_date: Value = p.get("accounting_date", Value::Bool(false))?;
        let fiscalyear: bool = p.get("fiscalyear", true)?;
        let sale: bool = p.get("sale", true)?;
        let purchase: bool = p.get("purchase", true)?;
        let tax: bool = p.get("tax", true)?;
        let hard: bool = p.get("hard", true)?;
        p.done()?;
        recs.ensure_one()?;
        let mut locks: Vec<Value> = Vec::new();

        if !accounting_date.is_truthy() {
            return Ok(Ret::Value(Value::from_vec(locks)));
        }

        let soft_lock_date_fields_to_check = [
            ("fiscalyear_lock_date", fiscalyear),
            ("sale_lock_date", sale),
            ("purchase_lock_date", purchase),
            ("tax_lock_date", tax),
        ];
        for (field, to_check) in soft_lock_date_fields_to_check {
            if !to_check {
                continue;
            }
            let violated = ret_value(
                recs.call("_get_violated_soft_lock_date", &[Value::from(field), accounting_date.clone()], &Object::new())
                    .await?,
                "_get_violated_soft_lock_date",
            )?;
            if violated.is_truthy() {
                locks.push(Value::Tuple(vec![violated, Value::from(field)]));
            }
        }

        if hard {
            let hard_lock_date = recs.get("user_hard_lock_date").await?;
            if let Some(date) = hard_lock_date.as_date() {
                if accounting_date.as_date().is_some_and(|d| d <= date) {
                    locks.push(Value::Tuple(vec![hard_lock_date.clone(), v!("hard_lock_date")]));
                }
            }
        }

        Ok(Ret::Value(Value::from_vec(locks)))
    }
}

odoo_orm::method! {
    /// `_format_lock_dates(self, lock_dates)` (company.py:868) — `@api.model`:
    /// format a list of lock dates as a string.
    /// :param lock_date_violations: list of tuple (lock_date, lock_date_field)
    /// :return: a (localized) string listing all the lock date fields and their values
    pub async fn _format_lock_dates(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let lock_dates: Value = p.get("lock_dates", Value::Bool(false))?;
        p.done()?;
        let mut sorted_dates = lock_dates.as_slice().unwrap_or(&[]).to_vec();
        sorted_dates.sort_by(|a, b| a.py_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let mut items: Vec<Value> = Vec::new();
        for entry in &sorted_dates {
            let (lock_date, field) = match entry.as_slice().and_then(|items| Some((items.first()?, items.get(1)?))) {
                Some(pair) => pair,
                None => return Err(OdooError::internal("lock_dates must be a list of (date, field) tuples")),
            };
            let field_name = field.to_string();
            let fields_get = super::util::call_object(recs, "fields_get", &[v!([field_name.as_str()])], &Object::new()).await?;
            let string = fields_get
                .get(&field_name)
                .and_then(Value::as_object)
                .and_then(|description| description.get("string"))
                .map(Value::to_string)
                .unwrap_or_default();
            items.push(Value::from(format!("{} ({})", string, format_date_value(recs, lock_date).await?)));
        }
        // `format_list(self.env, ...)` (tools/i18n.py:71) — the port is a
        // `todo!()` there until the CLDR list patterns exist.
        let formatted = odoo_tools::i18n::format_list(&Value::Null, &items, "standard", None)?;
        Ok(Ret::Value(Value::from(formatted)))
    }
}

odoo_orm::method! {
    /// `_get_violated_lock_dates(self, accounting_date, has_tax, journal)`
    /// (company.py:878): get all the lock dates affecting the current
    /// accounting_date.
    /// :param accounting_date: The accounting date
    /// :param has_tax: If any taxes are involved in the lines of the invoice
    /// :param journal: The affected journal
    /// :return: a list of tuples containing the lock dates ordered chronologically.
    pub async fn _get_violated_lock_dates(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let accounting_date: Value = p.get("accounting_date", Value::Bool(false))?;
        let has_tax: bool = p.get("has_tax", false)?;
        let journal_value: Value = p.get("journal", Value::Bool(false))?;
        p.done()?;
        let journal = recs_of_value(&journal_value, recs, "account.journal");
        let sale = !journal.is_empty() && journal.get("type").await? == v!("sale");
        let purchase = !journal.is_empty() && journal.get("type").await? == v!("purchase");
        let locks = ret_value(
            recs
                .call(
                    "_get_lock_date_violations",
                    &[
                        accounting_date.clone(),
                        Value::Bool(true),
                        Value::Bool(sale),
                        Value::Bool(purchase),
                        Value::Bool(has_tax),
                        Value::Bool(true),
                    ],
                    &Object::new(),
                )
                .await?,
            "_get_lock_date_violations",
        )?;
        let mut entries = locks.as_slice().unwrap_or(&[]).to_vec();
        entries.sort_by(|a, b| a.py_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        Ok(Ret::Value(Value::from_vec(entries)))
    }
}
