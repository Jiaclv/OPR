//! The tooling helpers of `AccountMove`
//! (`odoo/addons/account/models/account_move.py` lines 7961-8033 and
//! 8260-8272): `_first_date`, the `_field_will_change` family, the
//! `_disable_recursion` context manager and `_conditional_add_to_compute`.

use std::future::Future;

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::fields::field_key;
use odoo_orm::fields_numeric::monetary_get_currency_field;
use odoo_orm::fields_temporal::date_context_today;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_tools::sql::SQL;

use super::helpers::record_of_reference;

method! {
    /// `_first_date(self)` — `@api.model` (account_move.py:7965): the `date`
    /// of the oldest move of the company set, or today when there is none.
    pub async fn _first_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // first_line = self.env.execute_query(
        //     self.sudo()._search([], order="date ASC", limit=1).select(SQL('date')))
        let query = recs
            .sudo(true)
            ._search(&Domain::new(&v!([]))?, 0, Some(1), Some("date ASC"), true, false)
            .await?;
        let sql = query.select(&[SQL::new("date")?])?;
        let first_line = recs.env().execute_query(&sql).await?;
        // return first_line[0][0] if first_line else fields.Date.context_today(self)
        if let Some(value) = first_line.first().and_then(|row| row.first()) {
            return Ok(Ret::Value(value.clone()));
        }
        Ok(Ret::Value(Value::from(date_context_today(recs, None).await?)))
    }
}

method! {
    /// `_field_will_change(self, record, vals, field_name)` — `@api.model`
    /// (account_move.py:7970): whether writing ``vals`` on ``record`` changes
    /// ``field_name``. The `record` recordset travels as a `[model_name, ids]`
    /// reference (contract §14; see `helpers::record_of_reference`).
    pub async fn _field_will_change(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let record_value = p.get("record", Value::Null)?;
        let vals = p.get("vals", Value::Null)?;
        let field_name: String = p.get("field_name", String::new())?;
        p.done()?;
        let record = record_of_reference(recs, &record_value)?;
        let vals = vals.as_object().ok_or_else(|| OdooError::internal("vals must be a dict"))?;

        // if field_name not in vals: return False
        let Some(new_value) = vals.get(&field_name) else {
            return Ok(Ret::Value(Value::Bool(false)));
        };
        let field = record.class().get_field(&field_name)?;

        if field.ty == odoo_orm::fields::FieldType::Many2one {
            // record[field_name].id != vals[field_name] — the cache value of a
            // many2one is the id (an empty one reads as `False`/null, like the
            // Python `.id`)
            let current = record.get(&field_name).await?;
            let current_id = if current.is_truthy() { current } else { v!(false) };
            return Ok(Ret::Value(Value::from(!current_id.py_eq(new_value))));
        }
        if field.ty == odoo_orm::fields::FieldType::Many2many {
            // current_ids = set(record[field_name].ids)
            let mut current_ids: Vec<Id> = record.recs(&field_name).await?.ids().to_vec();
            current_ids.sort();
            current_ids.dedup();
            // after_write_ids = set(record.new({field_name: vals[field_name]})[field_name].ids)
            let mut new_vals = Object::new();
            new_vals.insert(field_name.clone(), new_value.clone());
            let new_record = record.new_record(new_vals, None, None).await?;
            let mut after_write_ids: Vec<Id> = new_record.recs(&field_name).await?.ids().to_vec();
            after_write_ids.sort();
            after_write_ids.dedup();
            return Ok(Ret::Value(Value::from(current_ids != after_write_ids)));
        }
        if field.ty == odoo_orm::fields::FieldType::One2many {
            return Ok(Ret::Value(Value::Bool(true)));
        }
        if field.ty == odoo_orm::fields::FieldType::Monetary {
            let currency_field_name =
                monetary_get_currency_field(field, &record).ok_or_else(|| {
                    OdooError::internal(format!("field {field_name} has no currency field"))
                })?;
            let currency = record.recs(&currency_field_name).await?;
            if !currency.is_empty() {
                // not record[currency_field].is_zero(record[field_name] - vals[field_name])
                let current = record.get(&field_name).await?.to_f64().unwrap_or(0.0);
                let new_amount = new_value.to_f64().unwrap_or(0.0);
                let is_zero = super::helpers::call_value(
                    currency
                        .call("is_zero", &[Value::from(current - new_amount)], &Object::new())
                        .await?,
                );
                return Ok(Ret::Value(Value::from(!is_zero.is_truthy())));
            }
            // a monetary field without currency falls through to the generic
            // comparison, like the Python chain of ifs
        }
        if field.ty == odoo_orm::fields::FieldType::Float {
            // record_value = field.convert_to_cache(record[field_name], record)
            let current = record.get(&field_name).await?;
            let record_value = field.convert_to_cache(&current, &record, false).await?;
            let to_write_value = field.convert_to_cache(new_value, &record, false).await?;
            return Ok(Ret::Value(Value::from(!record_value.py_eq(&to_write_value))));
        }
        let current = record.get(&field_name).await?;
        Ok(Ret::Value(Value::from(!current.py_eq(new_value))))
    }
}

method! {
    /// `_cleanup_write_orm_values(self, record, vals)` — `@api.model`
    /// (account_move.py:7991): the subset of ``vals`` that actually changes
    /// ``record``. The `record` reference travels as received (see
    /// `_field_will_change`).
    pub async fn _cleanup_write_orm_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let record_value = p.get("record", Value::Null)?;
        let vals = p.get("vals", Value::Null)?;
        p.done()?;
        let vals = vals.as_object().ok_or_else(|| OdooError::internal("vals must be a dict"))?;

        let mut cleaned_vals = vals.clone();
        for field_name in vals.keys() {
            let will_change = super::helpers::call_value(
                recs
                    .call(
                        "_field_will_change",
                        &[record_value.clone(), Value::Object(vals.clone()), Value::from(field_name.clone())],
                        &Object::new(),
                    )
                    .await?,
            );
            if !will_change.is_truthy() {
                cleaned_vals.shift_remove(field_name);
            }
        }
        Ok(Ret::Value(Value::Object(cleaned_vals)))
    }
}

method! {
    /// `_field_will_change_list(self, record, vals, fname_list)`
    /// (account_move.py:7999): the field names of ``fname_list`` that writing
    /// ``vals`` on ``record`` changes.
    pub async fn _field_will_change_list(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let record_value = p.get("record", Value::Null)?;
        let vals = p.get("vals", Value::Null)?;
        let fname_list: Vec<String> = p.get("fname_list", Vec::new())?;
        p.done()?;
        let vals = vals.as_object().ok_or_else(|| OdooError::internal("vals must be a dict"))?;

        let mut result: Vec<Value> = Vec::new();
        for fname in &fname_list {
            let will_change = super::helpers::call_value(
                recs
                    .call(
                        "_field_will_change",
                        &[record_value.clone(), Value::Object(vals.clone()), Value::from(fname.clone())],
                        &Object::new(),
                    )
                    .await?,
            );
            if will_change.is_truthy() {
                result.push(Value::from(fname.clone()));
            }
        }
        Ok(Ret::Value(Value::from_vec(result)))
    }
}

method! {
    /// `_disable_recursion(self, container, key, default=None, target=True)` —
    /// `@contextmanager` (account_move.py:8006): apply the context key to all
    /// environments inside this context manager.
    ///
    /// The `with` body cannot travel through the calling convention
    /// (contract §13); the logic is ported as [`disable_recursion`], which
    /// takes the body as a closure — the registered form is a `todo!` (see
    /// the status file).
    pub async fn _disable_recursion(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (recs, args, kwargs);
        todo!(
            "TODO(port): account_move.py:8006 the @contextmanager body cannot travel \
             through a dynamic call (contract §13); use the free function \
             disable_recursion(.., body)"
        );
    }
}

/// The body of `_disable_recursion` (account_move.py:8006): apply the context
/// key to all environments inside this context manager.
///
/// If the value linked to the key is the same as the target, yield `True`.
/// Check for the key both in the record's context and in the recursion stack.
///
/// :param container: deprecated, not used anymore
/// :param key: The context key to apply to the recordsets.
/// :param default: the default value of the context key, if it isn't defined
///                 yet in the context
/// :param target: the value of the context key meaning that we shouldn't
///                recurse
/// :return: True iff we should just exit the context manager — the body
///          receives it as its ``disabled`` argument.
pub async fn disable_recursion<F, Fut, T>(
    recs: &Records,
    container: &Value,
    key: &str,
    default: Value,
    target: Value,
    body: F,
) -> OdooResult<T>
where
    F: FnOnce(bool) -> Fut,
    Fut: Future<Output = OdooResult<T>>,
{
    let _ = container; // deprecated, not used anymore
    let cache = recs.env().cr().cache.clone();
    let stack_key = "account_disable_recursion_stack";

    // stack = self.env.cr.cache.setdefault(..., StackMap()); the stack travels
    // as a list of one-entry dicts (the levels of the Python StackMap)
    let current_val = {
        let guard = cache.lock().expect("cursor cache lock");
        let from_stack = guard
            .get(stack_key)
            .and_then(Value::as_slice)
            .and_then(|levels| {
                levels
                    .iter()
                    .rev()
                    .find_map(|level| level.as_object().and_then(|object| object.get(key)).cloned())
            });
        // except KeyError: current_val = self.env.context.get(key, default)
        from_stack.unwrap_or_else(|| {
            recs.env().context().get(key).cloned().unwrap_or_else(|| default.clone())
        })
    };

    let disabled = current_val.py_eq(&target);
    // stack.pushmap({key: target})
    {
        let mut guard = cache.lock().expect("cursor cache lock");
        let mut level = Object::new();
        level.insert(key.to_string(), target);
        let stack = guard
            .entry(stack_key.to_string())
            .or_insert_with(|| v!([]));
        match stack.as_array_mut() {
            Some(levels) => levels.push(Value::Object(level)),
            None => *stack = Value::Array(vec![Value::Object(level)]),
        }
    }
    let result = body(disabled).await;
    // finally: stack.popmap()
    {
        let mut guard = cache.lock().expect("cursor cache lock");
        if let Some(levels) = guard.get_mut(stack_key).and_then(Value::as_array_mut) {
            levels.pop();
        }
    }
    result
}

method! {
    /// `_conditional_add_to_compute(self, fname, condition)`
    /// (account_move.py:8264): add ``fname`` to compute on the records
    /// matching ``condition``.
    ///
    /// The ``condition`` callable cannot travel through a dynamic call
    /// (contract §13); the logic is ported as
    /// [`conditional_add_to_compute`], which takes the closure — the
    /// registered form is a `todo!` (see the status file).
    pub async fn _conditional_add_to_compute(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (recs, args, kwargs);
        todo!(
            "TODO(port): account_move.py:8264 the condition callable cannot travel \
             through a dynamic call (contract §13); use the free function \
             conditional_add_to_compute(.., condition)"
        );
    }
}

/// The body of `_conditional_add_to_compute` (account_move.py:8264): mark
/// ``fname`` to be computed on the records matching ``condition``.
pub async fn conditional_add_to_compute(
    recs: &Records,
    fname: &str,
    condition: impl for<'a> Fn(&'a Records) -> odoo_orm::models_recordset::BoxedPredicate<'a> + Send + Sync,
) -> OdooResult<()> {
    // field = self._fields[fname] — a KeyError on an unknown field, like Python
    recs.class().get_field(fname)?;
    let key = field_key(recs.model_name(), fname);
    let mut to_reset_ids: Vec<Id> = Vec::new();
    for move_ in recs.iter() {
        let origin = move_.origin();
        if condition(&move_).await?
            && !recs.env().is_protected(&key, &origin)?
            // (move._origin or not move[fname])
            && (!origin.is_empty() || !move_.get(fname).await?.is_truthy())
        {
            to_reset_ids.push(move_.id()?);
        }
    }
    let to_reset = recs.browse(to_reset_ids);
    to_reset.invalidate_recordset(Some(std::slice::from_ref(&fname)), false).await?;
    recs.env().add_to_compute(&key, &to_reset)?;
    Ok(())
}
