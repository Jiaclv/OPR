//! Port of `odoo/addons/account/models/account_bank_statement_line.py`
//! lines 354-509 and 481-519: the low-level methods (`default_get`, `new`,
//! `create`, `write`, `unlink`, `formatted_read_group`), the action methods
//! and the ondelete check of `AccountBankStatementLine`
//! (unit account-mdl-account_bank_statement_line).

use odoo::prelude::*;

use odoo_orm::fields::{field_key, FieldDef};
use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;

use super::helpers::prepare_move_line_default_vals_impl;
use super::{ids_of_value, m2o_id_value, rec_ids_value_of, ret_records, ret_value};

// ---------------------------------------------------------------------------
// LOW-LEVEL METHODS (account_bank_statement_line.py:354-479).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `default_get(self, fields)` (account_bank_statement_line.py:359) — `@api.model`.
    pub async fn default_get(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields: Vec<String> = p.get("fields", Vec::new())?;
        p.done()?;
        // self_ctx = self.with_context(is_statement_line=True)
        let self_ctx = recs.with_context(vals! {"is_statement_line": true});
        // defaults = super(AccountBankStatementLine, self_ctx).default_get(fields)
        let fields_value =
            Value::from_vec(fields.iter().map(|name| Value::from(name.as_str())).collect::<Vec<_>>());
        let ret = cx.call_super(&self_ctx, &[fields_value], kwargs).await?;
        let mut defaults = match ret {
            Ret::Value(value) => Object::from_value(&value)?,
            _ => return Err(OdooError::internal("default_get did not return a dict")),
        };
        if fields.iter().any(|name| name == "journal_id")
            && !defaults.get("journal_id").is_some_and(Value::is_truthy)
        {
            let journal = ret_records(
                recs.model("account.move").call("_search_default_journal", &[], &Object::new()).await?,
                "_search_default_journal",
            )?;
            defaults.insert("journal_id".to_string(), m2o_id_value(&journal));
        }

        if fields.iter().any(|name| name == "date")
            && !defaults.get("date").is_some_and(Value::is_truthy)
            && defaults.contains_key("journal_id")
        {
            // copy the date and statement from the latest transaction of the same
            // journal to help the user to enter the next transaction, they do not
            // have to enter the date and the statement every time until the
            // statement is completed. It is only possible if we know the journal
            // that is used, so it can only be done in a view in which the journal is
            // already set and so is single journal view.
            let journal_id = defaults.get("journal_id").cloned().unwrap_or(Value::Bool(false));
            let last_line = recs
                .search(&v!([v!(["journal_id", "=", journal_id]), v!(["state", "=", "posted"])]), 0, Some(1), None)
                .await?;
            let statement = last_line.recs("statement_id").await?;
            if !statement.is_empty() {
                let date = statement.get("date").await?;
                defaults.entry("date".to_string()).or_insert(date);
            } else if !last_line.is_empty() {
                let date = last_line.get("date").await?;
                defaults.entry("date".to_string()).or_insert(date);
            }
        }
        Ok(Ret::Value(Value::Object(defaults)))
    }
}

odoo_orm::method! {
    /// `new(self, values=None, origin=None, ref=None)` (account_bank_statement_line.py:382)
    /// — `@api.model`: the base `new()` runs in a context marking the statement
    /// line, so that the inherited account.move machinery sees it.
    pub async fn new(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let self_ctx = recs.with_context(vals! {"is_statement_line": true});
        cx.call_super(&self_ctx, args, kwargs).await
    }
}

odoo_orm::method! {
    /// `create(self, vals_list)` (account_bank_statement_line.py:386) —
    /// `@api.model_create_multi`. OVERRIDE.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list_value: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        let mut vals_list = vals_list_of(&vals_list_value)?;
        // OVERRIDE
        let mut counterpart_account_ids: Vec<Value> = Vec::with_capacity(vals_list.len());

        for vals in vals_list.iter_mut() {
            if vals.contains_key("statement_id") && !vals.contains_key("journal_id") {
                // Ensure the journal is the same as the statement one.
                // journal_id is a required field in the view, so it should be always
                // available if the user is creating the record, however, if a
                // sync/import modules tries to add a line to an existing statement
                // they can omit the journal field because it can be obtained from the
                // statement
                let statement = recs.model("account.bank.statement").browse(ids_of_value(
                    vals.get("statement_id").unwrap_or(&Value::Null),
                ));
                let journal = statement.recs("journal_id").await?;
                if !journal.is_empty() {
                    vals.insert("journal_id".to_string(), m2o_id_value(&journal));
                }
            }

            // Avoid having the same foreign_currency_id as currency_id.
            if vals.get("journal_id").is_some_and(Value::is_truthy)
                && vals.get("foreign_currency_id").is_some_and(Value::is_truthy)
            {
                let journal = recs
                    .model("account.journal")
                    .browse(ids_of_value(vals.get("journal_id").unwrap_or(&Value::Null)));
                let journal_currency_rec = journal.recs("currency_id").await?;
                let journal_currency = if journal_currency_rec.is_empty() {
                    journal.recs("company_id").await?.recs("currency_id").await?
                } else {
                    journal_currency_rec
                };
                let journal_currency_id = journal_currency.ids().first().and_then(|id| id.as_i64());
                let foreign_currency_id = vals.get("foreign_currency_id").and_then(Value::as_i64);
                if foreign_currency_id.is_some() && foreign_currency_id == journal_currency_id {
                    vals.insert("foreign_currency_id".to_string(), Value::Null);
                    vals.insert("amount_currency".to_string(), v!(0.0));
                }
            }

            // Force the move_type to avoid inconsistency with residual
            // 'default_move_type' inside the context.
            vals.insert("move_type".to_string(), v!("entry"));

            // Hack to force different account instead of the suspense account.
            counterpart_account_ids.push(
                vals.shift_remove("counterpart_account_id").unwrap_or(Value::Null),
            );

            // Set the amount to 0 if it's not specified.
            if !vals.contains_key("amount") {
                vals.insert("amount".to_string(), v!(0));
            }
        }

        // st_lines = super(AccountBankStatementLine,
        //                  self.with_context(is_statement_line=True)).create(
        //     [{'name': False, **vals} for vals in vals_list])
        let self_ctx = recs.with_context(vals! {"is_statement_line": true});
        let mut normalized: Vec<Value> = Vec::with_capacity(vals_list.len());
        for vals in &vals_list {
            let mut merged = Object::new();
            merged.insert("name".to_string(), Value::Bool(false));
            for (key, value) in vals {
                merged.insert(key.clone(), value.clone());
            }
            normalized.push(Value::Object(merged));
        }
        let normalized_args = [Value::from_vec(normalized)];
        let st_lines = ret_records(cx.call_super(&self_ctx, &normalized_args, kwargs).await?, "create")?;

        let mut to_create_lines_vals: Vec<Object> = Vec::new();
        for (i, st_line) in st_lines.iter().enumerate() {
            let vals = vals_list.get(i).ok_or_else(|| {
                OdooError::internal("create returned more records than values given")
            })?;
            if !vals.contains_key("line_ids") {
                let line_vals =
                    prepare_move_line_default_vals_impl(&st_line, counterpart_account_ids.get(i).cloned())
                        .await?;
                to_create_lines_vals.extend(line_vals);
            }
            let to_write = vals! {
                "statement_line_id": st_line.id()?.to_value(),
                "narration": st_line.get("narration").await?,
                "name": Value::Bool(false),
            };
            // Python:
            // `with self.env.protecting(
            //     self.env['account.move']._get_protected_vals(vals, st_line)):`
            let what = protected_vals(recs, vals, &st_line).await?;
            st_line.env().protecting(what, || {
                let to_write = to_write.clone();
                let st_line = st_line.clone();
                async move {
                    st_line
                        .recs("move_id")
                        .await?
                        .with_context(vals! {"clear_sequence_mixin_cache": false})
                        .write(to_write)
                        .await
                }
            })
            .await?;
        }
        recs.model("account.move.line").create(to_create_lines_vals).await?;
        let moves = st_lines.mapped_recs("move_id").await?;
        recs.env().add_to_compute(&field_key("account.move", "name"), &moves)?;

        // Otherwise field narration will be recomputed silently (at next flush)
        // when writing on partner_id
        recs.env().remove_to_compute(&field_key("account.move", "narration"), &moves)?;

        // We only post the entry when the st_lines has no statement, when having a
        // statement it either means we have a draft statement and then the move id
        // will be posted on post of the statement.
        // Or the statement was created and will be put in a statement after.
        if !recs.env().context().get("from_statement_view").is_some_and(Value::is_truthy) {
            moves.call("action_post", &[], &Object::new()).await?;
        }
        // Python: `return st_lines.with_env(self.env)` — clear the context
        Ok(Ret::Records(st_lines.with_env(recs.env().clone())))
    }
}

/// The `vals_list` argument of a `@api.model_create_multi` method: a list of
/// dicts (a single dict for backward compatibility, as in Python).
fn vals_list_of(value: &Value) -> OdooResult<Vec<Object>> {
    match value {
        Value::Object(_) => Ok(vec![Object::from_value(value)?]),
        Value::Null => Ok(Vec::new()),
        _ => {
            let items = Vec::<Value>::from_value(value)?;
            let mut vals_list = Vec::with_capacity(items.len());
            for item in &items {
                vals_list.push(Object::from_value(item)?);
            }
            Ok(vals_list)
        }
    }
}

/// The inlined body of `account.move._get_protected_vals(vals, records)`
/// (account_move.py:4008): the fields of ``vals`` that must not be invalidated
/// or recomputed while ``records`` is written.
///
/// Deviation: the Python helper returns `(fields, record)` pairs, whose
/// recordsets cannot travel through a dynamic call (contract §13), so the
/// registry logic is inlined here instead of calling
/// `account.move._get_protected_vals` (see the status file, Deviations).
async fn protected_vals(
    recs: &Records,
    vals: &Object,
    records: &Records,
) -> OdooResult<Vec<(Vec<FieldDef>, Records)>> {
    let registry = recs.env().registry();
    let class = registry.get_model(records.model_name())?;
    let field_computed = registry.field_computed()?;
    let mut protected: Vec<FieldDef> = Vec::new();
    for fname in vals.keys() {
        if fname == "tax_totals" {
            continue; // Skip protecting tax_totals since it is updated explicitly after create/write
        }
        let Ok(field) = class.get_field(fname) else {
            continue;
        };
        let is_writable_compute = field.compute.is_some() && field.readonly != Some(true);
        if field.inverse.is_some() || is_writable_compute {
            let key = field_key(&field.model_name, &field.name);
            // Python: `protected.update(self.pool.field_computed.get(field, [field]))`
            let computed = field_computed.get(&key).cloned().unwrap_or_else(|| vec![key.clone()]);
            for computed_key in computed {
                let Ok(computed_class) = registry.get_model(&computed_key.0) else { continue };
                let Ok(computed_field) = computed_class.get_field(&computed_key.1) else { continue };
                if !protected
                    .iter()
                    .any(|f| f.model_name == computed_field.model_name && f.name == computed_field.name)
                {
                    protected.push(computed_field.clone());
                }
            }
        }
    }
    if protected.is_empty() {
        return Ok(Vec::new());
    }
    // Python: `[(protected, rec) for rec in records]`
    Ok(vec![(protected, records.clone())])
}

odoo_orm::method! {
    /// `write(self, vals)` (account_bank_statement_line.py:445). OVERRIDE.
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;

        // Python: `res = super(AccountBankStatementLine,
        //          self.with_context(skip_readonly_check=True)).write(vals)`
        let self_ctx = recs.with_context(vals! {"skip_readonly_check": true});
        let normalized_args = [Value::Object(vals.clone())];
        let res = cx.call_super(&self_ctx, &normalized_args, kwargs).await?;
        // Python: `self._synchronize_to_moves(set(vals.keys()))` — a set; the
        // receiver only tests membership
        let changed_fields: Vec<Value> =
            vals.keys().map(|key| Value::from(key.as_str())).collect();
        recs.call("_synchronize_to_moves", &[Value::from_vec(changed_fields)], &Object::new()).await?;
        Ok(res)
    }
}

odoo_orm::method! {
    /// `unlink(self)` (account_bank_statement_line.py:452). OVERRIDE to unlink the
    /// inherited account.move (move_id field) as well.
    /// Here we clear the linked reco model on the reconciled lines to remove them
    /// from the smart button in the reco model view, since new 'matching_rules' can
    /// match directly aml.
    pub async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let line_ids = recs.recs("line_ids").await?;
        line_ids
            .recs("reconciled_lines_ids")
            .await?
            .set("reconcile_model_id", Value::Bool(false))
            .await?;
        let tracked_lines = recs
            .filtered(|stl| {
                Box::pin(async move {
                    Ok(stl.recs("company_id").await?.get("restrictive_audit_trail").await?.is_truthy())
                })
            })
            .await?;
        tracked_lines.recs("move_id").await?.call("button_cancel", &[], &Object::new()).await?;
        let moves_to_delete = recs.difference(&tracked_lines)?.recs("move_id").await?;
        let res = cx.call_super(recs, args, kwargs).await?;
        moves_to_delete
            .with_context(vals! {"force_delete": true})
            .call("unlink", &[], &Object::new())
            .await?;
        Ok(res)
    }
}

odoo_orm::method! {
    /// `formatted_read_group(self, domain, groupby=(), aggregates=(), having=(),
    /// offset=0, limit=None, order=None)` (account_bank_statement_line.py:465)
    /// — `@api.model`: add latest running_balance in the formatted_read_group.
    pub async fn formatted_read_group(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain: Value = p.get("domain", Value::Null)?;
        let groupby: Value = p.get("groupby", Value::Null)?;
        let aggregates: Value = p.get("aggregates", Value::Null)?;
        let having: Value = p.get("having", Value::Null)?;
        let offset: i64 = p.get("offset", 0)?;
        let limit: Option<i64> = p.opt("limit")?;
        let order: Option<String> = p.opt("order")?;
        p.done()?;
        // Python: `result = super().formatted_read_group(domain, groupby, aggregates,
        //          having=having, offset=offset, limit=limit, order=order)`
        let mut super_kwargs = Object::new();
        super_kwargs.insert("having".to_string(), having);
        super_kwargs.insert("offset".to_string(), Value::Int(offset));
        super_kwargs.insert(
            "limit".to_string(),
            limit.map(Value::Int).unwrap_or(Value::Null),
        );
        super_kwargs.insert(
            "order".to_string(),
            order.map(|order| Value::from(order.as_str())).unwrap_or(Value::Null),
        );
        let ret = cx.call_super(recs, &[domain.clone(), groupby.clone(), aggregates], &super_kwargs).await?;
        let mut result = match ret {
            Ret::Value(Value::Array(items)) => Value::Array(items),
            Ret::Value(Value::Null) => Value::array(),
            Ret::Value(value) => value,
            _ => return Err(OdooError::internal("formatted_read_group did not return a list")),
        };

        let show_running_balance_latest =
            recs.env().context().get("show_running_balance_latest").is_some_and(Value::is_truthy);
        let mut show_running_balance = false;
        // We loop over the content of groupby because the groupby date is in the
        // form of "date:granularity"
        if let Some(items) = groupby.as_slice() {
            for el in items {
                let el = el.to_string();
                if (el == "statement_id" || el == "journal_id" || el.starts_with("date"))
                    && show_running_balance_latest
                {
                    show_running_balance = true;
                    break;
                }
            }
        }
        if show_running_balance {
            let Some(items) = result.as_array_mut() else {
                if !result.is_null() {
                    return Err(OdooError::internal(
                        "formatted_read_group did not return a list of groups",
                    ));
                }
                return Ok(Ret::Value(result));
            };
            for group_line in items.iter_mut() {
                let obj = group_line
                    .as_object_mut()
                    .ok_or_else(|| OdooError::internal("formatted_read_group returned a non-dict group"))?;
                // Python: `group_line['__extra_domain'] + domain`
                let extra_domain = obj
                    .get("__extra_domain")
                    .ok_or_else(|| OdooError::internal("keyError: '__extra_domain'"))?;
                let mut domain_items = extra_domain.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
                domain_items.extend(domain.as_slice().map(<[Value]>::to_vec).unwrap_or_default());
                let group_domain = Value::from_vec(domain_items);
                let found = recs.search(&group_domain, 0, Some(1), None).await?;
                // Python: `.running_balance or 0.0`
                let running_balance = found.get("running_balance").await?;
                let running_balance =
                    if running_balance.is_truthy() { running_balance } else { v!(0.0) };
                obj.insert("running_balance".to_string(), running_balance);
            }
        }
        Ok(Ret::Value(result))
    }
}

// ---------------------------------------------------------------------------
// ACTION METHODS (account_bank_statement_line.py:481-509).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `action_undo_reconciliation(self)` (account_bank_statement_line.py:485):
    /// undo the reconciliation made on the statement line and reset their journal
    /// items to their original states.
    pub async fn action_undo_reconciliation(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for st_line in recs.iter() {
            let st_move = st_line.recs("move_id").await?;
            let review_state = st_line.get("review_state").await?;
            st_move.call("_check_review_state_access", &[review_state], &Object::new()).await?;
        }

        let line_ids = recs.recs("line_ids").await?;
        // Python: `self.line_ids.matched_debit_ids + self.line_ids.matched_credit_ids`
        let partials = line_ids
            .recs("matched_debit_ids")
            .await?
            .concat_one(&line_ids.recs("matched_credit_ids").await?)?;
        let mut domain_items: Vec<Value> =
            vec![v!(["tax_cash_basis_rec_id", "in", rec_ids_value_of(&partials)?])];
        // Python: `*self.env['account.move']._check_company_domain(self.line_ids.company_id)`
        let company_domain = recs
            .model("account.move")
            .call("_check_company_domain", &[rec_ids_value_of(&line_ids.recs("company_id").await?)?], &Object::new())
            .await?;
        let company_domain = ret_value(company_domain, "account.move._check_company_domain")?;
        domain_items.extend(company_domain.as_slice().map(<[Value]>::to_vec).unwrap_or_default());
        let caba_moves = recs.model("account.move").search(&Value::from_vec(domain_items), 0, None, None).await?;
        caba_moves.recs("line_ids").await?.call("_check_tax_lock_date", &[], &Object::new()).await?;

        // Here we clear the linked reco model on the reconciled lines to remove them
        // from the smart button in the reco model view, since new 'matching_rules'
        // can match directly aml.
        line_ids
            .recs("reconciled_lines_ids")
            .await?
            .set("reconcile_model_id", Value::Bool(false))
            .await?;
        line_ids.call("remove_move_reconcile", &[], &Object::new()).await?;
        recs.recs("payment_ids").await?.call("unlink", &[], &Object::new()).await?;

        for st_line in recs.iter() {
            let line_vals = prepare_move_line_default_vals_impl(&st_line, None).await?;
            // Python: `[Command.clear()] + [Command.create(vals) for vals in ...]`
            let mut commands = vec![Value::Tuple(vec![v!(5), v!(0), v!(0)])];
            for line_val in line_vals {
                commands.push(Value::Tuple(vec![v!(0), v!(0), Value::Object(line_val)]));
            }
            st_line
                .with_context(vals! {"force_delete": true, "skip_readonly_check": true})
                .write(vals! {"line_ids": Value::from_vec(commands)})
                .await?;
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// ONDELETE CHECK (account_bank_statement_line.py:515-519).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_check_allow_unlink(self)` (account_bank_statement_line.py:516) —
    /// `@api.ondelete(at_uninstall=False)`.
    pub async fn _check_allow_unlink(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let blocking = recs
            .recs("statement_id")
            .await?
            .filtered(|stmt| {
                Box::pin(async move {
                    Ok(stmt.get("is_statement_posted").await?.is_truthy()
                        && stmt.get("is_valid").await?.is_truthy()
                        && stmt.get("is_complete").await?.is_truthy())
                })
            })
            .await?;
        if !blocking.is_empty() {
            return Err(OdooError::user(
                "You can not delete a transaction from a valid statement.\n\
                 If you want to delete it, please remove the statement first.",
            ));
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Tests (the vals-list shape and the protected-fields computation, no
// database involved).
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use odoo_orm::environments::Environment;
    use odoo_orm::identifiers::Id;
    use odoo_orm::model_class::{ModelClass, ModelMeta};
    use odoo_orm::registry::Registry;

    #[test]
    fn test_vals_list_of_accepts_the_python_shapes() {
        // a list of dicts
        let list = vals_list_of(&v!([v!({"amount": 10}), v!({"amount": 20})])).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[1].get("amount").and_then(Value::as_i64), Some(20));
        // a single dict (backward compatibility, as in Python)
        let single = vals_list_of(&v!({"amount": 5})).unwrap();
        assert_eq!(single.len(), 1);
        assert_eq!(single[0].get("amount").and_then(Value::as_i64), Some(5));
        // `None` gives an empty list
        assert!(vals_list_of(&Value::Null).unwrap().is_empty());
    }

    /// A registry whose `account.bank.statement.line` carries a computed,
    /// writable field (`narration`) and a plain stored one (`amount`).
    fn protected_test_recs() -> Records {
        let mut registry = Registry::init("account_bsl_protected_test", Vec::new());
        let mut class = ModelClass::new(
            "account.bank.statement.line",
            ModelMeta::new("account.bank.statement.line"),
        );
        // `narration`: computed and writable (`readonly=False`, as the
        // `account.move` one), so protected; a computed field without an
        // inverse is readonly by default and would not be
        let mut narration = FieldDef::char("narration").compute("_compute_narration").readonly(false);
        narration.setup_attrs("account.bank.statement.line", "narration");
        class.fields.insert("narration".to_string(), narration);
        let mut amount = FieldDef::monetary("amount", "currency_id");
        amount.setup_attrs("account.bank.statement.line", "amount");
        class.fields.insert("amount".to_string(), amount);
        registry.set_model("account.bank.statement.line", Arc::new(class));
        let env = Environment::detached(Arc::new(registry));
        env.model("account.bank.statement.line").browse(Id::Db(1))
    }

    #[tokio::test]
    async fn test_protected_vals_collect_the_writable_computed_fields() {
        // Python `_get_protected_vals` (account_move.py:4008): the fields of
        // `vals` having an inverse, or a compute and not readonly, are
        // protected — here only `narration` qualifies.
        let recs = protected_test_recs();
        let mut vals = Object::new();
        vals.insert("narration".to_string(), v!("x"));
        vals.insert("amount".to_string(), v!(10.0));
        let what = protected_vals(&recs, &vals, &recs).await.unwrap();
        assert_eq!(what.len(), 1);
        let (fields, records) = &what[0];
        assert_eq!(fields.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), vec!["narration"]);
        assert_eq!(*records, recs);
    }

    #[tokio::test]
    async fn test_protected_vals_skip_tax_totals_and_empty_vals() {
        let recs = protected_test_recs();
        // `tax_totals` is skipped explicitly
        let mut vals = Object::new();
        vals.insert("tax_totals".to_string(), v!({}));
        vals.insert("unknown_field".to_string(), v!(1));
        let what = protected_vals(&recs, &vals, &recs).await.unwrap();
        assert!(what.is_empty());
    }
}
