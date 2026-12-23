//! Port of `odoo/addons/account/wizard/account_automatic_entry_wizard.py`
//! (unit account-wiz-account_automatic_entry_wizard), part 1: the `date`
//! default, the compute/inverse/constraint methods and the `default_get` of
//! `AccountAutomaticEntryWizard`. The move-dict builders and the `do_action`
//! flow live in [`super::automatic_entry_actions`].

use odoo::prelude::*;
use odoo_orm::fields_temporal::date_context_today;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::{
    ids_list_value_of, ids_of_value, m2o_id_value, percent_substitute, py_or, ret_opt_value, ret_value,
};

// ---------------------------------------------------------------------------
// The insertion-ordered maps of the Python dicts (Python dicts keep the
// insertion order; the unit crate has no direct `indexmap` dependency).
// ---------------------------------------------------------------------------

/// The mutable slot of ``key`` in an insertion-ordered map, appended with
/// ``default`` when missing (Python `d.setdefault(key, default())`).
pub(super) fn slot<'a, T>(map: &'a mut Vec<(String, T)>, key: &str, default: impl FnOnce() -> T) -> &'a mut T {
    if let Some(index) = map.iter().position(|(existing, _)| existing == key) {
        return &mut map[index].1;
    }
    map.push((key.to_string(), default()));
    let last = map.len() - 1;
    &mut map[last].1
}

/// The slot of ``key`` in an insertion-ordered map of `Object` values,
/// appended empty when missing (Python `defaultdict(dict)`).
pub(super) fn object_slot<'a>(map: &'a mut Vec<(String, Object)>, key: &str) -> &'a mut Object {
    slot(map, key, Object::new)
}

/// The value of ``key`` in an insertion-ordered map.
pub(super) fn map_get<'a, T>(map: &'a [(String, T)], key: &str) -> Option<&'a T> {
    map.iter().find(|(existing, _)| existing == key).map(|(_, value)| value)
}

// ---------------------------------------------------------------------------
// The `date` default.
// ---------------------------------------------------------------------------

method! {
    /// The `date` default (Python: `default=lambda self:
    /// fields.Date.context_today(self)`, account_automatic_entry_wizard.py:24):
    /// the current date in the user's timezone.
    pub async fn _default_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Value::from(date_context_today(recs, None).await?).into())
    }
}

// ---------------------------------------------------------------------------
// COMPUTE METHODS
// ---------------------------------------------------------------------------

method! {
    /// `_compute_expense_accrual_account(self)` (account_automatic_entry_wizard.py:58),
    /// `@api.depends('company_id')`.
    pub async fn _compute_expense_accrual_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let value = record.recs("company_id").await?.get("expense_accrual_account_id").await?;
            record.set("expense_accrual_account", value).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_expense_accrual_account(self)` (account_automatic_entry_wizard.py:62).
    pub async fn _inverse_expense_accrual_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let value = record.get("expense_accrual_account").await?;
            record.recs("company_id").await?.sudo(true).set("expense_accrual_account_id", value).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_revenue_accrual_account(self)` (account_automatic_entry_wizard.py:67),
    /// `@api.depends('company_id')`.
    pub async fn _compute_revenue_accrual_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let value = record.recs("company_id").await?.get("revenue_accrual_account_id").await?;
            record.set("revenue_accrual_account", value).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_revenue_accrual_account(self)` (account_automatic_entry_wizard.py:71).
    pub async fn _inverse_revenue_accrual_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let value = record.get("revenue_accrual_account").await?;
            record.recs("company_id").await?.sudo(true).set("revenue_accrual_account_id", value).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_journal_id(self)` (account_automatic_entry_wizard.py:76),
    /// `@api.depends('company_id')`.
    pub async fn _compute_journal_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let value = record.recs("company_id").await?.get("automatic_entry_default_journal_id").await?;
            record.set("journal_id", value).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_journal_id(self)` (account_automatic_entry_wizard.py:80).
    pub async fn _inverse_journal_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let value = record.get("journal_id").await?;
            record.recs("company_id").await?.sudo(true).set("automatic_entry_default_journal_id", value).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_constraint_percentage(self)` (account_automatic_entry_wizard.py:85),
    /// `@api.constrains('percentage', 'action')`.
    pub async fn _constraint_percentage(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let percentage = record.get("percentage").await?.to_f64().unwrap_or(0.0);
            if !(0.0 < percentage && percentage <= 100.0) && record.get("action").await? == v!("change_period") {
                return Err(OdooError::user("Percentage must be between 0 and 100"));
            }
        }
        Ok(Ret::None)
    }
}

/// `sum(record.move_line_ids.mapped(field))` — the sum of the float values.
pub(super) async fn sum_mapped_floats(lines: &Records, field: &str) -> OdooResult<f64> {
    let mut total = 0.0;
    for value in lines.mapped(field).await? {
        total += value.to_f64().ok_or_else(|| OdooError::internal(format!("{field} is not a float")))?;
    }
    Ok(total)
}

method! {
    /// `_compute_total_amount(self)` (account_automatic_entry_wizard.py:91),
    /// `@api.depends('percentage', 'move_line_ids')`.
    pub async fn _compute_total_amount(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            // `(record.percentage or 100) * sum(record.move_line_ids.mapped('balance')) / 100`
            let percentage = record.get("percentage").await?;
            let factor = if percentage.is_truthy() {
                percentage.to_f64().ok_or_else(|| OdooError::internal("percentage is not a float"))?
            } else {
                100.0
            };
            let balance = sum_mapped_floats(&record.recs("move_line_ids").await?, "balance").await?;
            record.set("total_amount", Value::from(factor * balance / 100.0)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_percentage(self)` (account_automatic_entry_wizard.py:96),
    /// `@api.depends('total_amount', 'move_line_ids')`.
    pub async fn _compute_percentage(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let balance = sum_mapped_floats(&record.recs("move_line_ids").await?, "balance").await?;
            // `total = (sum(record.move_line_ids.mapped('balance')) or record.total_amount)`
            let total = py_or(&Value::from(balance), &record.get("total_amount").await?)
                .to_f64()
                .unwrap_or(0.0);
            // `min() to avoid value being slightly over 100 due to rounding error`
            let percentage = if total != 0.0 {
                let total_amount = record.get("total_amount").await?.to_f64().unwrap_or(0.0);
                ((total_amount / total) * 100.0).min(100.0)
            } else {
                100.0
            };
            record.set("percentage", Value::from(percentage)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_account_type(self)` (account_automatic_entry_wizard.py:105),
    /// `@api.depends('move_line_ids')`.
    pub async fn _compute_account_type(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let balance = sum_mapped_floats(&record.recs("move_line_ids").await?, "balance").await?;
            let account_type = if balance < 0.0 { "income" } else { "expense" };
            record.set("account_type", account_type).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_lock_date_message(self)` (account_automatic_entry_wizard.py:110),
    /// `@api.depends('action', 'move_line_ids')`.
    pub async fn _compute_lock_date_message(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            record.set("lock_date_message", Value::Bool(false)).await?;
            if record.get("action").await? == v!("change_period") {
                for aml in record.recs("move_line_ids").await?.iter() {
                    // `aml.move_id._get_lock_date_message(aml.date, False)`
                    let ret = aml
                        .recs("move_id")
                        .await?
                        .call("_get_lock_date_message", &[aml.get("date").await?, v!(false)], &Object::new())
                        .await?;
                    if let Some(message) = ret_opt_value(ret, "account.move._get_lock_date_message")? {
                        record.set("lock_date_message", message).await?;
                        break;
                    }
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_display_currency_helper(self)` (account_automatic_entry_wizard.py:121),
    /// `@api.depends('destination_account_id')`.
    pub async fn _compute_display_currency_helper(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            // `bool(record.destination_account_id.currency_id)`
            let has_currency = !record.recs("destination_account_id").await?.recs("currency_id").await?.is_empty();
            record.set("display_currency_helper", Value::from(has_currency)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_date(self)` (account_automatic_entry_wizard.py:126),
    /// `@api.constrains('date', 'move_line_ids')`.
    pub async fn _check_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            for move_ in wizard.recs("move_line_ids").await?.mapped_recs("move_id").await?.iter() {
                // `move._get_violated_lock_dates(wizard.date, False)`
                let ret = move_
                    .call("_get_violated_lock_dates", &[wizard.get("date").await?, v!(false)], &Object::new())
                    .await?;
                if let Some(violated_lock_dates) = ret_opt_value(ret, "account.move._get_violated_lock_dates")? {
                    // `self.env['res.company']._format_lock_dates(violated_lock_dates)`
                    let lock_date_info = ret_value(
                        recs.model("res.company")
                            .call("_format_lock_dates", &[violated_lock_dates], &Object::new())
                            .await?,
                        "res.company._format_lock_dates",
                    )?;
                    let message =
                        percent_substitute("The date selected is protected by: %(lock_date_info)s.", &[(
                            "lock_date_info",
                            lock_date_info.to_string(),
                        )])?;
                    return Err(OdooError::validation(message));
                }
            }
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// DEFAULTS
// ---------------------------------------------------------------------------

method! {
    /// `default_get(self, fields)` (account_automatic_entry_wizard.py:137),
    /// `@api.model` — extends 'base'.
    pub async fn default_get(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields: Vec<String> = p.opt("fields")?
            .ok_or_else(|| OdooError::internal("default_get() missing 1 required positional argument: 'fields'"))?;
        p.done()?;
        let mut res = match cx.call_super(recs, args, kwargs).await? {
            Ret::Value(value) => value.as_object().cloned().unwrap_or_default(),
            Ret::None => Object::new(),
            _ => return Err(OdooError::internal("default_get did not return a dict")),
        };
        // `if not set(fields) & set(['move_line_ids', 'company_id'])`
        if !fields.iter().any(|name| name == "move_line_ids" || name == "company_id") {
            return Ok(Ret::Value(Value::Object(res)));
        }

        if recs.env().context().get("active_model").map(Value::to_string).as_deref() != Some("account.move.line")
            || !recs.env().context().get("active_ids").is_some_and(Value::is_truthy)
        {
            return Err(OdooError::user("This can only be used on journal items"));
        }
        let active_ids = recs.env().context().req("active_ids")?.clone();
        let move_line_ids = recs.model("account.move.line").browse(ids_of_value(&active_ids));
        res.insert(
            "move_line_ids".to_string(),
            Value::from_vec([Value::Tuple(vec![v!(6), v!(0), Value::from_vec(ids_list_value_of(&move_line_ids))])]),
        );

        for move_ in move_line_ids.mapped_recs("move_id").await?.iter() {
            if move_.get("state").await? != v!("posted") {
                return Err(OdooError::user(
                    "Oops! You can only change the period or account for posted entries! Other ones aren't up for an adventure like that!",
                ));
            }
        }
        for move_line in move_line_ids.iter() {
            if move_line.get("reconciled").await?.is_truthy() {
                return Err(OdooError::user(
                    "Oops! You can only change the period or account for items that are not yet reconciled! Other ones aren't up for an adventure like that!",
                ));
            }
        }
        // `move_line_ids[0]` — Python raises IndexError on an empty selection
        let first = move_line_ids.at(0)?;
        let root_id = first.recs("company_id").await?.get("root_id").await?;
        for line in move_line_ids.iter() {
            if line.recs("company_id").await?.get("root_id").await? != root_id {
                return Err(OdooError::user(
                    "You cannot use this wizard on journal entries belonging to different companies.",
                ));
            }
        }
        // `res['company_id'] = move_line_ids[0].company_id.root_id.id`
        res.insert("company_id".to_string(), m2o_id_value(&first.recs("company_id").await?.recs("root_id").await?));

        // `allowed_actions = set(dict(self._fields['action'].selection))`
        let field = recs.class().get_field("action")?;
        let odoo_orm::fields::FieldArgs::Selection {
            selection: Some(odoo_orm::fields::SelectionSpec::Static(pairs)),
            ..
        } = &field.args
        else {
            return Err(OdooError::internal("the 'action' selection is not static"));
        };
        let mut allowed_actions: Vec<String> = pairs.iter().map(|(key, _)| key.clone()).collect();
        if let Some(default_action) = recs.env().context().opt::<String>("default_action")? {
            allowed_actions = vec![default_action];
        }
        let first_account_type = first.recs("account_id").await?.get("account_type").await?;
        for line in move_line_ids.iter() {
            if line.recs("account_id").await?.get("account_type").await? != first_account_type {
                allowed_actions.retain(|action| action != "change_period"); // set.discard
                break;
            }
        }
        let action = match allowed_actions.pop() {
            Some(action) => action,
            None => return Err(OdooError::user("No possible action found with the selected lines.")),
        };
        res.insert("action".to_string(), Value::from(action.as_str()));
        Ok(Ret::Value(Value::Object(res)))
    }
}

